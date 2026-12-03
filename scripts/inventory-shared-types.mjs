#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

export const INVENTORY_FORMAT_VERSION = 1;
export const DEFAULT_INVENTORY_PATH =
  "docs/backend-inventory/shared-contract-inventory.json";
export const DEFAULT_DOCUMENTATION_PATH =
  "docs/backend-inventory/shared-contracts.md";

const REVIEW_CLASSIFICATIONS = new Set([
  "executable-nondata",
  "explicit-semantic-library-mapping",
  "generated-data",
  "node-only-callable",
  "unsupported-build-failure",
]);
const LIBRARY_CONSTRUCTS = new Set([
  "Buffer",
  "Date",
  "LuxonDateTime",
  "Promise",
  "React",
  "URL",
  "Uint8Array",
]);
const IMPLEMENTATION_ACTIONS = new Set([
  "generate-rust-data",
  "generate-rust-data-with-mapping",
  "manual-rust-port",
  "node-renderer-only",
  "retain-browser-client",
  "retain-multiple-scopes",
  "unsupported",
]);
const NODE_ONLY_BINDINGS = new Set([
  "shared/contracts/ssrRenderer.ts#PublicSsrRendererArtifact",
  "shared/lib/ssrDocumentTemplate.ts#assemblePublicSsrDocument",
  "shared/lib/ssrDocumentTemplate.ts#serializePublicSsrSnapshot",
  "shared/lib/ssrStream.ts#SsrStreamRenderer",
  "shared/lib/ssrStream.ts#renderSsrStreamToString",
]);
const NODE_RENDERER_EVIDENCE = new Map([
  [
    "shared/contracts/ssrRenderer.ts#PublicSsrRendererArtifact",
    ["server/ssr/artifacts.ts#PublicSsrRendererArtifact"],
  ],
  [
    "shared/lib/ssrDocumentTemplate.ts#assemblePublicSsrDocument",
    ["client/entry-server.tsx#assemblePublicSsrDocument"],
  ],
  [
    "shared/lib/ssrDocumentTemplate.ts#serializePublicSsrSnapshot",
    [
      "client/entry-server.tsx#assemblePublicSsrDocument",
      "shared/lib/ssrDocumentTemplate.ts#assemblePublicSsrDocument",
    ],
  ],
  [
    "shared/lib/ssrStream.ts#SsrStreamRenderer",
    ["client/entry-server.tsx#renderSsrStreamToString"],
  ],
  [
    "shared/lib/ssrStream.ts#renderSsrStreamToString",
    ["client/entry-server.tsx#renderSsrStreamToString"],
  ],
]);
const SNAPSHOT_UNKNOWN_OCCURRENCES = new Set([
  "shared/contracts/ssrRenderer.ts#PublicSsrRenderDocumentInput.snapshot:UnknownKeyword",
  "shared/lib/ssrDocumentTemplate.ts#assemblePublicSsrDocument.arg:<destructured>.snapshot:UnknownKeyword",
  "shared/lib/ssrDocumentTemplate.ts#serializePublicSsrSnapshot.arg:input:UnknownKeyword",
]);
const COMPUTED_DATA_POLICIES = new Map([
  [
    "shared/contracts/publicApiOperations.ts#advertisedPublicApiOperations",
    {
      evidence: [
        "shared/contracts/publicApiOperations.ts#publicApiOperations",
        "tests/server/openapi-contract.test.ts",
      ],
      policy: "derived-public-api-filter-data",
      targetDomain: "advertised-public-api-operation-list",
    },
  ],
  [
    "shared/contracts/publicApiOperations.ts#dataSourcesPublicApiOperations",
    {
      evidence: [
        "shared/contracts/publicApiOperations.ts#publicApiOperations",
        "tests/server/openapi-contract.test.ts",
      ],
      policy: "derived-public-api-filter-data",
      targetDomain: "data-source-public-api-operation-list",
    },
  ],
  [
    "shared/contracts/publicApiOperations.ts#openApiOperations",
    {
      evidence: [
        "shared/contracts/publicApiOperations.ts#publicApiOperations",
        "tests/server/openapi-contract.test.ts",
      ],
      policy: "derived-public-api-filter-data",
      targetDomain: "openapi-operation-list",
    },
  ],
  [
    "shared/lib/alertSubscriptions.ts#ALERT_SUBSCRIPTION_CHANNEL_IDS",
    {
      evidence: [
        "shared/lib/alertSubscriptions.ts#ALERT_SUBSCRIPTION_CHANNELS",
        "tests/shared/alert-subscriptions.test.ts",
      ],
      policy: "derived-alert-channel-id-data",
      targetDomain: "alert-subscription-channel-id-list",
    },
  ],
  [
    "shared/lib/fareCollectionPolicy.ts#FARE_COLLECTION_POLICY",
    {
      evidence: [
        "shared/lib/fareCollectionPolicy.ts#FARE_COLLECTION_POLICY",
        "tests/shared/fareCollectionPolicy.test.ts",
      ],
      policy: "audited-fare-policy-data",
      targetDomain: "fare-collection-policy-list",
    },
  ],
  [
    "shared/lib/ssrRoutes.ts#PUBLIC_SSR_ROUTE_MANIFEST",
    {
      evidence: [
        "shared/lib/ssrRoutes.ts#PUBLIC_SSR_ROUTE_MANIFEST",
        "tests/shared/ssr-policy.test.ts",
      ],
      policy: "derived-public-ssr-route-data",
      targetDomain: "public-ssr-route-manifest",
    },
  ],
]);
const SOURCE_EXTENSION_PATTERN = /(?:\.d)?\.(?:cts|mts|ts|tsx)$/u;
const ALLOWED_MAPPING_POLICIES = new Set([
  "audited-fare-policy-data",
  "callable-boundary-input",
  "callable-library-boundary",
  "callable-nondata-exception",
  "derived-alert-channel-id-data",
  "derived-public-api-filter-data",
  "derived-public-ssr-route-data",
  "javascript-date-instant",
  "luxon-zoned-datetime",
  "redacted-json-validation-output",
  "renderer-callable-promise",
  "seo-mates-cardinality-only",
  "unvalidated-public-ssr-snapshot",
]);

// hash stable content
const sha256 = (value) =>
  crypto.createHash("sha256").update(value).digest("hex");

// normalize paths
const slash = (value) => value.split(path.sep).join("/");

// order strings
const compareText = (left, right) => left.localeCompare(right, "en");

// detect child paths
const isInside = (parent, child) => {
  const relative = path.relative(parent, child);
  return (
    relative === "" ||
    (!relative.startsWith("..") && !path.isAbsolute(relative))
  );
};

// read every filesystem entry
const walkSharedFiles = (sharedRoot) => {
  const files = [];
  const directories = [sharedRoot];
  // exhaust the shared tree
  while (directories.length > 0) {
    const directory = directories.pop();
    const entries = fs.readdirSync(directory, { withFileTypes: true });
    // reject links before classifying files
    for (const entry of entries) {
      const absolutePath = path.join(directory, entry.name);
      // never follow a hidden source outside the shared root
      if (entry.isSymbolicLink()) {
        throw new Error(
          `Unsupported shared symlink: ${slash(path.relative(path.dirname(sharedRoot), absolutePath))}. ` +
            "Replace it with a reviewed in-root file; inventory discovery never follows symlinks."
        );
      }
      // descend into real directories only
      if (entry.isDirectory()) {
        directories.push(absolutePath);
        continue;
      }
      // retain every real file for later classification
      if (entry.isFile()) {
        files.push(absolutePath);
      }
    }
  }
  return files.sort(compareText);
};

// recognize all TypeScript source variants
const isTypeScriptSource = (filePath) =>
  SOURCE_EXTENSION_PATTERN.test(filePath);

// walk one usage tree without following links
const walkUsageSources = (root) => {
  const files = [];
  const directories = fs.existsSync(root) ? [root] : [];
  // exhaust the requested usage tree
  while (directories.length > 0) {
    const directory = directories.pop();
    // inspect every real child
    for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
      const absolutePath = path.join(directory, entry.name);
      // never follow usage symlinks outside the repository tree
      if (entry.isSymbolicLink()) continue;
      // descend into real directories
      if (entry.isDirectory()) {
        directories.push(absolutePath);
        continue;
      }
      // retain TypeScript usage sources only
      if (entry.isFile() && isTypeScriptSource(absolutePath)) {
        files.push(absolutePath);
      }
    }
  }
  return files.sort(compareText);
};

// resolve one import to a discovered shared source
const resolveSharedImport = (repositoryRoot, importer, specifier) => {
  let basePath;
  // resolve the repository shared alias
  if (specifier.startsWith("shared/")) {
    basePath = path.join(repositoryRoot, specifier);
  } else if (specifier.startsWith(".")) {
    basePath = path.resolve(path.dirname(importer), specifier);
  } else {
    return null;
  }
  const sharedRoot = path.join(repositoryRoot, "shared");
  // reject imports outside the shared tree
  if (!isInside(sharedRoot, basePath)) return null;
  const candidates = [
    basePath,
    ...[".ts", ".tsx", ".mts", ".cts", ".d.ts", ".d.mts", ".d.cts"].map(
      (extension) => `${basePath}${extension}`
    ),
    ...["index.ts", "index.tsx", "index.mts", "index.cts"].map((name) =>
      path.join(basePath, name)
    ),
  ];
  // select the first real shared source
  for (const candidate of candidates) {
    if (fs.existsSync(candidate) && fs.statSync(candidate).isFile()) {
      return repositoryPath(repositoryRoot, candidate);
    }
  }
  return null;
};

// collect actual client/server/test imports for reviewed scope evidence
const discoverBindingUsage = (repositoryRoot, bindings) => {
  const byId = new Map(bindings.map((binding) => [binding.id, binding]));
  const usage = new Map(
    bindings.map((binding) => [
      binding.id,
      {
        browserClient: new Set(),
        nodeRenderer: new Set(),
        server: new Set(),
        tests: new Set(),
      },
    ])
  );
  const roots = ["client", "server", "tests"];
  // inspect every consumer tree
  for (const rootName of roots) {
    const root = path.join(repositoryRoot, rootName);
    // inspect every consumer source
    for (const filePath of walkUsageSources(root)) {
      const sourcePath = repositoryPath(repositoryRoot, filePath);
      const sourceFile = ts.createSourceFile(
        sourcePath,
        fs.readFileSync(filePath, "utf8"),
        ts.ScriptTarget.Latest,
        true
      );
      const scope = sourcePath.startsWith("tests/")
        ? "tests"
        : sourcePath === "client/entry-server.tsx"
          ? "nodeRenderer"
          : sourcePath.startsWith("client/")
            ? "browserClient"
            : "server";
      // inspect static import declarations
      for (const statement of sourceFile.statements) {
        if (
          !ts.isImportDeclaration(statement) ||
          !ts.isStringLiteral(statement.moduleSpecifier)
        ) {
          continue;
        }
        const target = resolveSharedImport(
          repositoryRoot,
          filePath,
          statement.moduleSpecifier.text
        );
        // skip package and unresolved imports
        if (!target || !statement.importClause) continue;
        const imported = [];
        // retain default import identity
        if (statement.importClause.name) imported.push("default");
        const bindingsClause = statement.importClause.namedBindings;
        // retain named import identities
        if (bindingsClause && ts.isNamedImports(bindingsClause)) {
          for (const element of bindingsClause.elements) {
            imported.push(element.propertyName?.text ?? element.name.text);
          }
        }
        // resolve namespace property references precisely
        if (bindingsClause && ts.isNamespaceImport(bindingsClause)) {
          const namespaceName = bindingsClause.name.text;
          const visit = (node) => {
            // retain direct namespace member reads
            if (
              ts.isPropertyAccessExpression(node) &&
              ts.isIdentifier(node.expression) &&
              node.expression.text === namespaceName
            ) {
              imported.push(node.name.text);
            }
            ts.forEachChild(node, visit);
          };
          visit(sourceFile);
        }
        // join each actual imported export to its binding
        for (const exportName of new Set(imported)) {
          const id = `${target}#${exportName}`;
          // ignore imports not represented by an effective binding
          if (!byId.has(id)) continue;
          usage.get(id)[scope].add(`${sourcePath}#${exportName}`);
        }
      }
    }
  }
  // persist stable evidence arrays on every binding
  return bindings.map((binding) => {
    const found = usage.get(binding.id);
    return {
      ...binding,
      usageEvidence: {
        browserClient: [...found.browserClient].sort(compareText),
        nodeRenderer: [...found.nodeRenderer].sort(compareText),
        server: [...found.server].sort(compareText),
        tests: [...found.tests].sort(compareText),
      },
    };
  });
};

// produce root-relative source ids
const repositoryPath = (repositoryRoot, filePath) => {
  const absolutePath = path.resolve(filePath);
  // keep repository declarations portable
  if (isInside(repositoryRoot, absolutePath)) {
    return slash(path.relative(repositoryRoot, absolutePath));
  }
  const normalized = slash(absolutePath);
  const nodeModulesIndex = normalized.lastIndexOf("/node_modules/");
  // keep external package ids portable
  if (nodeModulesIndex >= 0) {
    return normalized.slice(nodeModulesIndex + 1);
  }
  return `external/${path.basename(absolutePath)}`;
};

// format compiler diagnostics
const diagnosticText = (repositoryRoot, diagnostic) => {
  const message = ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n");
  // include a stable source location when present
  if (diagnostic.file && diagnostic.start !== undefined) {
    const position = diagnostic.file.getLineAndCharacterOfPosition(
      diagnostic.start
    );
    return `${repositoryPath(repositoryRoot, diagnostic.file.fileName)}:${position.line + 1}:${position.character + 1} TS${diagnostic.code}: ${message}`;
  }
  return `TS${diagnostic.code}: ${message}`;
};

// load the authoritative compiler configuration
const createSharedProgram = (repositoryRoot, sourcePaths) => {
  const configPath = path.join(repositoryRoot, "server/tsconfig.json");
  const config = ts.readConfigFile(configPath, ts.sys.readFile);
  // reject unreadable configuration
  if (config.error) {
    throw new Error(diagnosticText(repositoryRoot, config.error));
  }
  const parsed = ts.parseJsonConfigFileContent(
    config.config,
    ts.sys,
    path.dirname(configPath),
    {
      composite: false,
      declaration: false,
      declarationMap: false,
      noEmit: true,
      rootDir: repositoryRoot,
    },
    configPath
  );
  const configErrors = parsed.errors.filter((item) => item.code !== 18003);
  // reject configuration diagnostics other than the replaced include-root set
  if (configErrors.length > 0) {
    throw new Error(
      configErrors
        .map((item) => diagnosticText(repositoryRoot, item))
        .join("\n")
    );
  }
  const program = ts.createProgram({
    options: parsed.options,
    rootNames: sourcePaths,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // stop before inventorying an unsupported build
  if (diagnostics.length > 0) {
    throw new Error(
      "Shared TypeScript compiler inventory failed:\n" +
        diagnostics
          .map((item) => diagnosticText(repositoryRoot, item))
          .join("\n")
    );
  }
  return program;
};

// read a declaration name without compiler ids
const declarationName = (declaration) => {
  // preserve declared names where available
  if (declaration.name && typeof declaration.name.getText === "function") {
    return declaration.name.getText(declaration.getSourceFile());
  }
  // identify source files and anonymous declarations stably
  if (ts.isSourceFile(declaration)) {
    return "<module>";
  }
  return "<anonymous>";
};

// build one stable declaration tuple
const declarationTuple = (repositoryRoot, declaration) => {
  const sourceFile = declaration.getSourceFile();
  const position = sourceFile.getLineAndCharacterOfPosition(
    declaration.getStart(sourceFile)
  );
  const sourcePath = repositoryPath(repositoryRoot, sourceFile.fileName);
  const kind = ts.SyntaxKind[declaration.kind];
  const name = declarationName(declaration);
  const textHash = sha256(declaration.getText(sourceFile));
  return [
    sourcePath,
    kind,
    name,
    position.line + 1,
    position.character + 1,
    textHash,
  ];
};

// convert a tuple to a stable declaration id
const declarationId = (tuple) =>
  `${tuple[0]}#${tuple[1]}:${tuple[2]}@${tuple[3]}:${tuple[4]}:${tuple[5].slice(0, 12)}`;

// retain declarations without duplicating schema members
const isInventoryDeclaration = (declaration) =>
  ts.isClassDeclaration(declaration) ||
  ts.isEnumDeclaration(declaration) ||
  ts.isFunctionDeclaration(declaration) ||
  ts.isInterfaceDeclaration(declaration) ||
  ts.isModuleDeclaration(declaration) ||
  ts.isTypeAliasDeclaration(declaration) ||
  (ts.isVariableDeclaration(declaration) &&
    ts.isVariableDeclarationList(declaration.parent) &&
    ts.isVariableStatement(declaration.parent.parent));

// resolve aliases without depending on symbol ids
const canonicalSymbol = (checker, initialSymbol) => {
  let symbol = initialSymbol;
  const visited = new Set();
  // follow named/default/re-export aliases safely
  while (symbol && (symbol.flags & ts.SymbolFlags.Alias) !== 0) {
    // stop malformed alias cycles
    if (visited.has(symbol)) {
      break;
    }
    visited.add(symbol);
    const next = checker.getAliasedSymbol(symbol);
    // stop unresolved aliases
    if (!next || next === symbol) {
      break;
    }
    symbol = next;
  }
  return symbol;
};

// collect syntax-level re-export provenance
const sourceExportProvenance = (checker, repositoryRoot, sourceFile) => {
  const explicit = new Map();
  const starTargets = [];
  // inspect every top-level export form
  for (const statement of sourceFile.statements) {
    // collect export declarations
    if (ts.isExportDeclaration(statement)) {
      const moduleSymbol = statement.moduleSpecifier
        ? checker.getSymbolAtLocation(statement.moduleSpecifier)
        : undefined;
      const target = moduleSymbol?.declarations?.[0]?.getSourceFile();
      const from = target
        ? repositoryPath(repositoryRoot, target.fileName)
        : null;
      // collect export-star and namespace forms
      if (!statement.exportClause) {
        starTargets.push(from);
        continue;
      }
      // collect export-star-as namespace forms
      if (ts.isNamespaceExport(statement.exportClause)) {
        explicit.set(statement.exportClause.name.text, {
          from,
          kind: "namespace-reexport",
        });
        continue;
      }
      // collect named aliases and re-exports
      for (const element of statement.exportClause.elements) {
        explicit.set(element.name.text, {
          from,
          importedName: element.propertyName?.text ?? element.name.text,
          kind: statement.moduleSpecifier ? "named-reexport" : "local-alias",
        });
      }
      continue;
    }
    // collect default and export-equals assignments
    if (ts.isExportAssignment(statement)) {
      explicit.set(statement.isExportEquals ? "export=" : "default", {
        from: null,
        kind: statement.isExportEquals ? "export-equals" : "default",
      });
      continue;
    }
    const modifiers = ts.canHaveModifiers(statement)
      ? (ts.getModifiers(statement) ?? [])
      : [];
    const exported = modifiers.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    );
    // ignore non-exported declarations
    if (!exported) {
      continue;
    }
    const isDefault = modifiers.some(
      (modifier) => modifier.kind === ts.SyntaxKind.DefaultKeyword
    );
    // collect exported variable declarations
    if (ts.isVariableStatement(statement)) {
      // record every binding declared by the statement
      for (const declaration of statement.declarationList.declarations) {
        explicit.set(declaration.name.getText(sourceFile), {
          from: null,
          kind: "local",
        });
      }
      continue;
    }
    const name = isDefault ? "default" : statement.name?.text;
    // record named/default declarations
    if (name) {
      explicit.set(name, { from: null, kind: isDefault ? "default" : "local" });
    }
  }
  return {
    explicit,
    starTargets: starTargets.filter(Boolean).sort(compareText),
  };
};

// detect runtime-computed non-callable values
const hasExecutableInitializer = (declarations) => {
  let executable = false;
  // inspect all binding declarations
  for (const declaration of declarations) {
    const initializer = declaration.initializer;
    // skip declarations without a value initializer
    if (!initializer) {
      continue;
    }
    // scan initializer behavior
    const visit = (node) => {
      // stop after the first executable construct
      if (executable) {
        return;
      }
      // distinguish computed data from literal/static declarations
      if (
        ts.isCallExpression(node) ||
        ts.isNewExpression(node) ||
        ts.isAwaitExpression(node) ||
        ts.isYieldExpression(node)
      ) {
        executable = true;
        return;
      }
      ts.forEachChild(node, visit);
    };
    visit(initializer);
  }
  return executable;
};

// test descendant relationships
const containsNode = (container, target) =>
  target.pos >= container.pos && target.end <= container.end;

// name one type occurrence path segment
const occurrenceMemberName = (node, sourceFile) => {
  // retain literal and identifier member names
  if (
    node.name &&
    (ts.isIdentifier(node.name) ||
      ts.isStringLiteral(node.name) ||
      ts.isNumericLiteral(node.name))
  ) {
    return node.name.getText(sourceFile);
  }
  return ts.isParameter(node) ? "<destructured>" : "<anonymous>";
};

// locate one exact any or unknown occurrence
const typeOccurrence = (repositoryRoot, keyword, declaration) => {
  const sourceFile = declaration.getSourceFile();
  const segments = [];
  let direction = "data";
  let current = keyword;
  // walk from the keyword to its owning declaration
  while (current && current !== declaration) {
    const parent = current.parent;
    // stop malformed synthetic parent chains
    if (!parent) {
      break;
    }
    // retain record index-value semantics
    if (ts.isTypeReferenceNode(parent)) {
      const argumentIndex = parent.typeArguments?.findIndex((item) =>
        containsNode(item, keyword)
      );
      const typeName = parent.typeName.getText(sourceFile);
      // distinguish open-object values from ordinary generics
      if (typeName === "Record" && argumentIndex === 1) {
        segments.unshift("[indexValue]");
      } else if (
        (typeName === "Array" || typeName === "ReadonlyArray") &&
        argumentIndex === 0
      ) {
        segments.unshift("[]");
      } else if (argumentIndex !== undefined && argumentIndex >= 0) {
        segments.unshift(`<typeArg${argumentIndex}>`);
      }
    }
    // retain array element semantics
    if (ts.isArrayTypeNode(parent)) {
      segments.unshift("[]");
    }
    // retain tuple element positions
    if (ts.isTupleTypeNode(parent)) {
      const tupleIndex = parent.elements.findIndex((item) =>
        containsNode(item, keyword)
      );
      segments.unshift(`[${tupleIndex}]`);
    }
    // retain exact property/member names
    if (
      ts.isPropertySignature(parent) ||
      ts.isPropertyDeclaration(parent)
    ) {
      segments.unshift(occurrenceMemberName(parent, sourceFile));
    }
    // retain callable input names and direction
    if (ts.isParameter(parent)) {
      segments.unshift(`arg:${occurrenceMemberName(parent, sourceFile)}`);
      direction = "input";
    }
    // retain callable output direction
    if (
      ts.isFunctionLike(parent) &&
      parent.type &&
      containsNode(parent.type, keyword) &&
      direction !== "input"
    ) {
      segments.unshift("return");
      direction = "output";
    }
    current = parent;
  }
  const rootName = declarationName(declaration);
  const pathSegments = [rootName, ...segments];
  const sourcePath = repositoryPath(repositoryRoot, sourceFile.fileName);
  return {
    declaration: declarationId(declarationTuple(repositoryRoot, declaration)),
    direction,
    id: `${sourcePath}#${pathSegments.join(".")}:${ts.SyntaxKind[keyword.kind]}`,
    path: pathSegments.join("."),
  };
};

// resolve one actual external library construct from compiler symbols
const resolvedLibraryConstruct = (checker, repositoryRoot, node) => {
  const initial = checker.getSymbolAtLocation(node);
  const symbol = initial ? canonicalSymbol(checker, initial) : null;
  // reject unresolved and locally shadowed names
  if (!symbol) return null;
  const name = symbol.getName();
  const sources = (symbol.declarations ?? []).map((declaration) =>
    repositoryPath(repositoryRoot, declaration.getSourceFile().fileName)
  );
  const fromTypeScriptLib = sources.some((source) =>
    source.startsWith("node_modules/typescript/lib/lib.")
  );
  const fromLuxon = sources.some(
    (source) =>
      source.startsWith("node_modules/luxon/") ||
      source.startsWith("node_modules/@types/luxon/")
  );
  const fromReact = sources.some(
    (source) =>
      source.startsWith("node_modules/react/") ||
      source.startsWith("node_modules/@types/react/")
  );
  const fromNode = sources.some((source) =>
    source.startsWith("node_modules/@types/node/")
  );
  // map only the actual Luxon DateTime declaration
  if (name === "DateTime" && fromLuxon) return "LuxonDateTime";
  // map only actual React package declarations
  if (fromReact) return "React";
  // map actual JavaScript/Node library declarations
  if (name === "Date" && fromTypeScriptLib) return "Date";
  if (name === "Promise" && fromTypeScriptLib) return "Promise";
  if (name === "Uint8Array" && fromTypeScriptLib) return "Uint8Array";
  if (name === "URL" && (fromTypeScriptLib || fromNode)) return "URL";
  if (name === "Buffer" && fromNode) return "Buffer";
  return null;
};

// identify construct markers from syntax and resolved types
const collectTypeFacts = (checker, repositoryRoot, rootSymbol) => {
  const canonicalDeclarations = new Map();
  const sharedDeclarations = new Map();
  const externalDeclarations = new Map();
  const constructs = new Set();
  const unknownOccurrences = new Map();
  const visitedSymbols = new Set();
  const visitedTypes = new Set();
  let callSignatures = 0;
  let constructSignatures = 0;

  // classify declaration ownership
  const recordDeclaration = (declaration, canonical = false) => {
    const tuple = declarationTuple(repositoryRoot, declaration);
    const id = declarationId(tuple);
    const sourcePath = tuple[0];
    // separate public canonical declarations
    if (canonical) {
      canonicalDeclarations.set(id, tuple);
    }
    // retain only top-level/named declarations to avoid schema-field duplication
    if (canonical || isInventoryDeclaration(declaration)) {
      // separate reachable repository declarations from package declarations
      if (sourcePath.startsWith("shared/")) {
        sharedDeclarations.set(id, tuple);
      } else {
        externalDeclarations.set(id, tuple);
      }
    }
    return id;
  };

  // mark syntax constructs and referenced symbols
  const scanDeclaration = (
    declaration,
    collectLibraries,
    collectOccurrences
  ) => {
    // recursively inspect declaration syntax
    const visit = (
      node,
      typeContext = false,
      implementationContext = false
    ) => {
      const inType =
        typeContext || ts.isTypeNode(node) || ts.isHeritageClause(node);
      // retain exact optional syntax independently of compiler defaults
      if (node.questionToken) {
        constructs.add("optionalQuestionToken");
      }
      // retain TypeScript construct families for P4
      if (ts.isConditionalTypeNode(node)) constructs.add("conditionalType");
      if (ts.isMappedTypeNode(node)) constructs.add("mappedType");
      if (ts.isIndexedAccessTypeNode(node)) constructs.add("indexedAccessType");
      if (ts.isTemplateLiteralTypeNode(node))
        constructs.add("templateLiteralType");
      if (ts.isTypeParameterDeclaration(node))
        constructs.add("genericTypeParameter");
      if (ts.isTypeQueryNode(node)) constructs.add("typeQuery");
      if (ts.isImportTypeNode(node)) constructs.add("importType");
      if (ts.isInferTypeNode(node)) constructs.add("inferType");
      if (!implementationContext && node.kind === ts.SyntaxKind.AnyKeyword) {
        constructs.add("any");
      }
      if (
        collectOccurrences &&
        !implementationContext &&
        node.kind === ts.SyntaxKind.UnknownKeyword
      ) {
        constructs.add("unknown");
        const occurrence = typeOccurrence(repositoryRoot, node, declaration);
        unknownOccurrences.set(occurrence.id, occurrence);
      }
      if (node.kind === ts.SyntaxKind.NeverKeyword) constructs.add("never");
      if (node.kind === ts.SyntaxKind.NumberKeyword) constructs.add("number");
      // retain library objects requiring explicit review
      if (collectLibraries && inType && ts.isIdentifier(node)) {
        const libraryConstruct = resolvedLibraryConstruct(
          checker,
          repositoryRoot,
          node
        );
        // retain only compiler-resolved external library types
        if (libraryConstruct) constructs.add(libraryConstruct);
        // follow type references into private/shared declarations
        if (inType && !implementationContext) {
          const symbol = checker.getSymbolAtLocation(node);
          // visit only resolved type symbols
          if (symbol) visitSymbol(symbol);
        }
      }
      // separate callable signatures from implementation bodies
      if (ts.isFunctionLike(node) && node.body) {
        // inspect every callable input type
        for (const parameter of node.parameters) {
          visit(parameter, false, implementationContext);
        }
        // inspect an explicit callable output type
        if (node.type) {
          visit(node.type, true, implementationContext);
        }
        visit(node.body, false, true);
        return;
      }
      // propagate type context to children
      ts.forEachChild(node, (child) =>
        visit(child, inType, implementationContext)
      );
    };
    visit(declaration);
  };

  // visit reachable declaration symbols
  const visitSymbol = (inputSymbol, canonical = false) => {
    const symbol = canonicalSymbol(checker, inputSymbol);
    // stop unresolved and cyclic symbols
    if (!symbol || visitedSymbols.has(symbol)) {
      return;
    }
    visitedSymbols.add(symbol);
    const declarations = symbol.declarations ?? [];
    let hasSharedDeclaration = false;
    // record every merged declaration
    for (const declaration of declarations) {
      const id = recordDeclaration(declaration, canonical);
      // do not traverse package/library declaration graphs
      if (!id.startsWith("shared/")) {
        continue;
      }
      hasSharedDeclaration = true;
      const declarationCarriesPrivateTypes =
        ts.isClassDeclaration(declaration) ||
        ts.isInterfaceDeclaration(declaration) ||
        ts.isTypeAliasDeclaration(declaration);
      scanDeclaration(
        declaration,
        canonical || declarationCarriesPrivateTypes,
        canonical || isInventoryDeclaration(declaration)
      );
    }
    // do not expand package and TypeScript library types
    if (!hasSharedDeclaration) {
      return;
    }
    const declaration = declarations[0];
    const hasNamedDeclaredType = declarations.some(
      (item) =>
        ts.isClassDeclaration(item) ||
        ts.isClassExpression(item) ||
        ts.isEnumDeclaration(item) ||
        ts.isInterfaceDeclaration(item) ||
        ts.isTypeAliasDeclaration(item) ||
        ts.isTypeParameterDeclaration(item)
    );
    // inspect named declared type meaning without widening anonymous type literals
    if (declaration && hasNamedDeclaredType) {
      visitType(checker.getDeclaredTypeOfSymbol(symbol));
    }
    const hasValueDeclaration = declarations.some(
      (item) =>
        ts.isEnumMember(item) ||
        ts.isFunctionDeclaration(item) ||
        ts.isGetAccessorDeclaration(item) ||
        ts.isMethodDeclaration(item) ||
        ts.isMethodSignature(item) ||
        ts.isParameter(item) ||
        ts.isPropertyDeclaration(item) ||
        ts.isPropertySignature(item) ||
        ts.isSetAccessorDeclaration(item) ||
        ts.isVariableDeclaration(item)
    );
    // inspect inferred/value type meaning
    if (
      declaration &&
      hasValueDeclaration &&
      (symbol.flags & ts.SymbolFlags.Value) !== 0
    ) {
      visitType(checker.getTypeOfSymbolAtLocation(symbol, declaration));
    }
  };

  // traverse public TypeChecker type relationships
  const visitType = (type) => {
    // stop recursive type graphs
    if (!type || visitedTypes.has(type)) {
      return;
    }
    visitedTypes.add(type);
    if ((type.flags & ts.TypeFlags.Any) !== 0) constructs.add("any");
    // exact unknown syntax is recorded by its shared declaration occurrence
    if ((type.flags & ts.TypeFlags.Never) !== 0) constructs.add("never");
    if ((type.flags & ts.TypeFlags.NumberLike) !== 0) constructs.add("number");
    // follow aliases and named declarations
    if (type.aliasSymbol) visitSymbol(type.aliasSymbol);
    if (type.symbol) visitSymbol(type.symbol);
    // preserve generic arguments before stopping at external containers
    if (
      (type.flags & ts.TypeFlags.Object) !== 0 &&
      (type.objectFlags & ts.ObjectFlags.Reference) !== 0
    ) {
      // inspect every public type argument
      for (const argument of checker.getTypeArguments(type))
        visitType(argument);
    }
    const symbolDeclarations = [
      ...(type.symbol?.declarations ?? []),
      ...(type.aliasSymbol?.declarations ?? []),
      ...(type.target?.symbol?.declarations ?? []),
    ];
    const hasSharedNamedType = symbolDeclarations.some((declaration) =>
      repositoryPath(
        repositoryRoot,
        declaration.getSourceFile().fileName
      ).startsWith("shared/")
    );
    const isExternalNamedType =
      !hasSharedNamedType &&
      symbolDeclarations.some(
        (declaration) =>
          !repositoryPath(
            repositoryRoot,
            declaration.getSourceFile().fileName
          ).startsWith("shared/")
      );
    // avoid expanding lib and package internals
    if (isExternalNamedType) {
      return;
    }
    // traverse union and intersection constituents
    if (type.isUnionOrIntersection()) {
      for (const member of type.types) visitType(member);
      return;
    }
    // primitive types have no contract-owned members
    if ((type.flags & ts.TypeFlags.Object) === 0) {
      return;
    }
    const calls = checker.getSignaturesOfType(type, ts.SignatureKind.Call);
    const constructsForType = checker.getSignaturesOfType(
      type,
      ts.SignatureKind.Construct
    );
    callSignatures += calls.length;
    constructSignatures += constructsForType.length;
    // traverse callable inputs and outputs
    for (const signature of [...calls, ...constructsForType]) {
      const signatureDeclaration = signature.getDeclaration();
      // record shared callable declarations
      if (signatureDeclaration) recordDeclaration(signatureDeclaration);
      // traverse callable parameters
      for (const parameter of signature.getParameters()) visitSymbol(parameter);
      visitType(checker.getReturnTypeOfSignature(signature));
    }
    // traverse object properties
    for (const property of checker.getPropertiesOfType(type)) {
      visitSymbol(property);
      const declaration =
        property.valueDeclaration ?? property.declarations?.[0];
      // traverse property types with a concrete location
      if (declaration)
        visitType(checker.getTypeOfSymbolAtLocation(property, declaration));
    }
    // traverse index signatures
    for (const indexInfo of checker.getIndexInfosOfType(type))
      visitType(indexInfo.type);
    // traverse interface/class base types
    if (
      (type.flags & ts.TypeFlags.Object) !== 0 &&
      (type.objectFlags & (ts.ObjectFlags.Class | ts.ObjectFlags.Interface)) !==
        0
    ) {
      for (const baseType of checker.getBaseTypes(type) ?? [])
        visitType(baseType);
    }
  };

  visitSymbol(rootSymbol, true);
  const canonicalIds = new Set(canonicalDeclarations.keys());
  const reachableShared = [...sharedDeclarations.entries()]
    .filter(([id]) => !canonicalIds.has(id))
    .sort(([left], [right]) => compareText(left, right));
  return {
    callSignatures,
    canonicalDeclarations: [...canonicalDeclarations.values()].sort(
      compareDeclarationTuple
    ),
    constructSignatures,
    constructs: [...constructs].sort(compareText),
    externalDeclarationIds: [...externalDeclarations.keys()].sort(compareText),
    reachableSharedDeclarations: reachableShared.map(([, tuple]) => tuple),
    unknownOccurrences: [...unknownOccurrences.values()].sort((left, right) =>
      compareText(left.id, right.id)
    ),
  };
};

// order declaration tuples
function compareDeclarationTuple(left, right) {
  return compareText(JSON.stringify(left), JSON.stringify(right));
}

// describe the type/value meaning of a binding
const bindingMeaning = (checker, symbol, facts) => {
  const hasType = (symbol.flags & ts.SymbolFlags.Type) !== 0;
  const hasValue = (symbol.flags & ts.SymbolFlags.Value) !== 0;
  const declaration = symbol.valueDeclaration ?? symbol.declarations?.[0];
  const valueType =
    hasValue && declaration
      ? checker.getTypeOfSymbolAtLocation(symbol, declaration)
      : null;
  const callable = valueType
    ? checker.getSignaturesOfType(valueType, ts.SignatureKind.Call).length > 0
    : false;
  const constructable = valueType
    ? checker.getSignaturesOfType(valueType, ts.SignatureKind.Construct)
        .length > 0
    : false;
  return {
    callable,
    constructable,
    containsCallable: facts.callSignatures > 0 || facts.constructSignatures > 0,
    hasType,
    hasValue,
  };
};

// derive one export binding without applying a review decision
const discoverBinding = ({
  checker,
  exportName,
  exportPath,
  repositoryRoot,
  sourceFile,
  sourceSymbol,
  provenance,
}) => {
  const targetSymbol = canonicalSymbol(checker, sourceSymbol);
  const facts = collectTypeFacts(checker, repositoryRoot, targetSymbol);
  const targetDeclarations = targetSymbol?.declarations ?? [];
  const bindingDeclarations = sourceSymbol.declarations ?? [];
  const id = `${repositoryPath(repositoryRoot, sourceFile.fileName)}#${exportPath.join(".")}`;
  return {
    bindingDeclarations: bindingDeclarations
      .map((item) => declarationTuple(repositoryRoot, item))
      .sort(compareDeclarationTuple),
    canonicalDeclarations: facts.canonicalDeclarations,
    constructFlags: facts.constructs,
    executableInitializer: hasExecutableInitializer(targetDeclarations),
    exportName,
    exportPath,
    externalDeclarationIds: facts.externalDeclarationIds,
    id,
    meaning: bindingMeaning(checker, targetSymbol, facts),
    provenance,
    reachableSharedDeclarations: facts.reachableSharedDeclarations,
    review: null,
    signatureCounts: {
      call: facts.callSignatures,
      construct: facts.constructSignatures,
    },
    unknownOccurrences: facts.unknownOccurrences,
  };
};

// determine whether a symbol exposes namespace exports
const namespaceExports = (checker, symbol) => {
  const target = canonicalSymbol(checker, symbol);
  // skip ordinary values/types and enums
  if (
    !target ||
    (target.flags &
      (ts.SymbolFlags.NamespaceModule | ts.SymbolFlags.ValueModule)) ===
      0
  ) {
    return [];
  }
  return checker.getExportsOfModule(target);
};

// recursively enumerate effective exports and namespace members
const discoverSourceBindings = (checker, repositoryRoot, sourceFile) => {
  const moduleSymbol = checker.getSymbolAtLocation(sourceFile);
  // retain zero-export source files without bindings
  if (!moduleSymbol) {
    return [];
  }
  const provenance = sourceExportProvenance(
    checker,
    repositoryRoot,
    sourceFile
  );
  const bindings = [];

  // enumerate one namespace/module level
  const visitExports = (symbols, prefix, ancestors) => {
    const ordered = [...symbols].sort((left, right) =>
      compareText(left.getName(), right.getName())
    );
    // enumerate every effective export binding
    for (const symbol of ordered) {
      const exportName = symbol.getName();
      const exportPath = [...prefix, exportName];
      const explicit =
        prefix.length === 0 ? provenance.explicit.get(exportName) : null;
      const bindingProvenance = explicit ?? {
        from: null,
        kind:
          prefix.length > 0
            ? "namespace-member"
            : provenance.starTargets.length > 0
              ? "star-reexport"
              : "local",
        starTargets: prefix.length === 0 ? provenance.starTargets : undefined,
      };
      bindings.push(
        discoverBinding({
          checker,
          exportName,
          exportPath,
          provenance: bindingProvenance,
          repositoryRoot,
          sourceFile,
          sourceSymbol: symbol,
        })
      );
      const target = canonicalSymbol(checker, symbol);
      const nested = namespaceExports(checker, symbol);
      // stop namespace cycles while preserving the cycle binding
      if (nested.length === 0 || ancestors.has(target)) {
        continue;
      }
      visitExports(nested, exportPath, new Set([...ancestors, target]));
    }
  };

  visitExports(
    checker.getExportsOfModule(moduleSymbol),
    [],
    new Set([moduleSymbol])
  );
  return bindings.sort((left, right) => compareText(left.id, right.id));
};

// classify raw JSON only after filesystem discovery
const discoverRawJson = (repositoryRoot, jsonPaths) =>
  jsonPaths.map((filePath) => {
    const id = repositoryPath(repositoryRoot, filePath);
    const bytes = fs.readFileSync(filePath);
    return {
      bytes: bytes.byteLength,
      contentHash: sha256(bytes),
      id,
      review: null,
    };
  });

// summarize declaration kinds without hard-coded counts
const declarationCounts = (bindings) => {
  const declarations = new Map();
  // de-duplicate canonical declaration tuples
  for (const binding of bindings) {
    // collect every canonical declaration
    for (const tuple of binding.canonicalDeclarations) {
      declarations.set(declarationId(tuple), tuple);
    }
  }
  const byKind = {};
  // count each canonical declaration kind
  for (const tuple of declarations.values()) {
    byKind[tuple[1]] = (byKind[tuple[1]] ?? 0) + 1;
  }
  return {
    byKind: Object.fromEntries(
      Object.entries(byKind).sort(([left], [right]) => compareText(left, right))
    ),
    total: declarations.size,
  };
};

// summarize review classifications
const classificationCounts = (items) => {
  const counts = {};
  // count reviewed and pending rows explicitly
  for (const item of items) {
    const classification = item.review?.classification ?? "unclassified";
    counts[classification] = (counts[classification] ?? 0) + 1;
  }
  return Object.fromEntries(
    Object.entries(counts).sort(([left], [right]) => compareText(left, right))
  );
};

// finalize computed counts and content hash
const finalizeInventory = (inventory) => {
  const canonicalValues = new Map();
  // collapse re-export aliases for canonical value counts
  for (const binding of inventory.bindings.filter(
    (item) => item.meaning.hasValue
  )) {
    const key = JSON.stringify(binding.canonicalDeclarations);
    // retain one meaning per canonical value declaration set
    if (!canonicalValues.has(key)) canonicalValues.set(key, binding.meaning);
  }
  const callableBindings = [...canonicalValues.values()].filter(
    (meaning) => meaning.callable
  ).length;
  const valueBindings = canonicalValues.size;
  const base = {
    ...inventory,
    counts: {
      bindings: inventory.bindings.length,
      canonicalDeclarations: declarationCounts(inventory.bindings),
      classification: classificationCounts(inventory.bindings),
      rawJson: inventory.rawJson.length,
      rawJsonClassification: classificationCounts(inventory.rawJson),
      sourceClassification: classificationCounts(inventory.sourceFiles),
      sourceFiles: inventory.sourceFiles.length,
      typeBindings: inventory.bindings.filter(
        (binding) => binding.meaning.hasType
      ).length,
      valueBindings: {
        callable: callableBindings,
        noncallable: valueBindings - callableBindings,
        total: valueBindings,
      },
    },
  };
  const withoutHash = { ...base };
  delete withoutHash.contentHash;
  return {
    ...base,
    contentHash: sha256(`${JSON.stringify(withoutHash, null, 2)}\n`),
  };
};

// discover sources, exports, declarations, and raw JSON before review joins
export const discoverSharedInventory = (repositoryRoot = process.cwd()) => {
  const normalizedRoot = path.resolve(repositoryRoot);
  const sharedRoot = path.join(normalizedRoot, "shared");
  // require the single canonical shared root
  if (!fs.existsSync(sharedRoot)) {
    throw new Error(`Shared source root is missing: ${sharedRoot}`);
  }
  // reject a linked root before traversal can follow it
  if (fs.lstatSync(sharedRoot).isSymbolicLink()) {
    throw new Error(
      "Unsupported shared symlink: shared. Replace it with the canonical in-root directory; inventory discovery never follows symlinks."
    );
  }
  const files = walkSharedFiles(sharedRoot);
  const sourcePaths = files.filter(isTypeScriptSource);
  const jsonPaths = files.filter((filePath) => filePath.endsWith(".json"));
  const program = createSharedProgram(normalizedRoot, sourcePaths);
  const checker = program.getTypeChecker();
  const bindings = [];
  // enumerate every filesystem-discovered source, including zero-export files
  const sourceFiles = sourcePaths.map((filePath) => {
    const sourceFile = program.getSourceFile(filePath);
    // fail rather than silently lose a compiler root
    if (!sourceFile) {
      throw new Error(
        `TypeScript did not load discovered source: ${repositoryPath(normalizedRoot, filePath)}`
      );
    }
    const sourceBindings = discoverSourceBindings(
      checker,
      normalizedRoot,
      sourceFile
    );
    bindings.push(...sourceBindings);
    const content = fs.readFileSync(filePath);
    return {
      bytes: content.byteLength,
      contentHash: sha256(content),
      exportedBindingIds: sourceBindings.map((binding) => binding.id),
      id: repositoryPath(normalizedRoot, filePath),
      lines: sourceFile.getLineAndCharacterOfPosition(sourceFile.end).line + 1,
      review: null,
    };
  });
  return finalizeInventory({
    bindings: discoverBindingUsage(
      normalizedRoot,
      bindings.sort((left, right) => compareText(left.id, right.id))
    ),
    compiler: {
      config: "server/tsconfig.json",
      rootDir: ".",
      typescriptVersion: ts.version,
    },
    formatVersion: INVENTORY_FORMAT_VERSION,
    rawJson: discoverRawJson(normalizedRoot, jsonPaths),
    sourceFiles,
  });
};

// reject duplicate artifact rows before map conversion
const duplicateIds = (items) => {
  const seen = new Set();
  const duplicates = new Set();
  // detect every repeated stable id
  for (const item of items ?? []) {
    // record duplicate ids
    if (seen.has(item.id)) duplicates.add(item.id);
    seen.add(item.id);
  }
  return [...duplicates].sort(compareText);
};

// normalize review key order and arrays
const normalizedReview = (review) => {
  // preserve an explicit unreviewed row
  if (!review) return null;
  return {
    classification: review.classification ?? null,
    implementation: review.implementation
      ? {
          action: review.implementation.action ?? null,
          evidence: [...(review.implementation.evidence ?? [])].sort(
            compareText
          ),
        }
      : null,
    owner: review.owner ?? null,
    reason: review.reason ?? null,
    retainedScopes: [...(review.retainedScopes ?? [])]
      .map((scope) => ({
        evidence: [...(scope.evidence ?? [])].sort(compareText),
        scope: scope.scope ?? null,
      }))
      .sort((left, right) => compareText(left.scope, right.scope)),
    semanticMappings: [...(review.semanticMappings ?? [])]
      .map((mapping) => ({
        construct: mapping.construct ?? null,
        direction: mapping.direction ?? null,
        evidence: [...(mapping.evidence ?? [])].sort(compareText),
        occurrenceId: mapping.occurrenceId ?? null,
        owner: mapping.owner ?? null,
        policy: mapping.policy ?? null,
        symbolEvidence: [...(mapping.symbolEvidence ?? [])].sort(compareText),
        targetDomain: mapping.targetDomain ?? null,
      }))
      .sort((left, right) =>
        compareText(
          `${left.construct}:${left.occurrenceId}:${left.policy}`,
          `${right.construct}:${right.occurrenceId}:${right.policy}`
        )
      ),
    testEvidence: [...(review.testEvidence ?? [])].sort(compareText),
  };
};

// join filesystem/compiler discovery to independently reviewed rows
export const mergeInventoryReviews = (discovered, reviewed = null) => {
  const priorBindings = new Map(
    (reviewed?.bindings ?? []).map((item) => [item.id, item.review])
  );
  const priorRawJson = new Map(
    (reviewed?.rawJson ?? []).map((item) => [item.id, item.review])
  );
  const priorSources = new Map(
    (reviewed?.sourceFiles ?? []).map((item) => [item.id, item.review])
  );
  return finalizeInventory({
    ...discovered,
    bindings: discovered.bindings.map((binding) => ({
      ...binding,
      review: normalizedReview(priorBindings.get(binding.id)),
    })),
    rawJson: discovered.rawJson.map((item) => ({
      ...item,
      review: normalizedReview(priorRawJson.get(item.id)),
    })),
    sourceFiles: discovered.sourceFiles.map((item) => ({
      ...item,
      review: normalizedReview(priorSources.get(item.id)),
    })),
  });
};

// collect every declaration id reachable from a binding
const bindingDeclarationIds = (binding) => [
  ...binding.canonicalDeclarations.map(declarationId),
  ...binding.reachableSharedDeclarations.map(declarationId),
];

// select direct behavioral tests or honest inventory coverage
export const requiredBindingTestEvidence = (binding) => {
  const direct = binding.usageEvidence?.tests ?? [];
  return direct.length > 0
    ? direct
    : ["tests/scripts/shared-types-inventory.test.ts"];
};

// derive reviewed nonexclusive runtime retention from actual consumers
export const requiredRetainedScopes = (binding) => {
  // retain the audited pure renderer surface only in Node
  if (NODE_ONLY_BINDINGS.has(binding.id)) {
    return [
      {
        evidence: NODE_RENDERER_EVIDENCE.get(binding.id),
        scope: "node-renderer",
      },
    ];
  }
  // data declarations have generation ownership rather than runtime scope
  if (!binding.meaning.containsCallable) return [];
  const scopes = [];
  const usage = binding.usageEvidence ?? {
    browserClient: [],
    nodeRenderer: [],
    server: [],
  };
  // retain direct browser consumers in the browser client
  if (usage.browserClient.length > 0) {
    scopes.push({ evidence: usage.browserClient, scope: "browser-client" });
  }
  // retain direct entry-server consumers in the pure Node renderer
  if (usage.nodeRenderer.length > 0) {
    scopes.push({ evidence: usage.nodeRenderer, scope: "node-renderer" });
  }
  // map current server consumers to planned Rust parity ownership
  if (usage.server.length > 0) {
    scopes.push({
      evidence: [
        ...usage.server,
        ".omx/plans/rust-backend/adr.md#D1",
      ],
      scope: "rust-manual-port",
    });
  }
  // keep unused/shared-only callables visible in the approved Rust plan
  if (scopes.length === 0) {
    scopes.push({
      evidence: [
        binding.id,
        ".omx/plans/rust-backend/adr.md#D8",
      ],
      scope: "rust-manual-port",
    });
  }
  return scopes.sort((left, right) => compareText(left.scope, right.scope));
};

// flatten exact implementation evidence from reviewed retained scopes
const requiredImplementationEvidence = (binding) => [
  binding.id,
  ...new Set(
    requiredRetainedScopes(binding).flatMap((scope) => scope.evidence)
  ),
];

// determine exact required unknown policies from symbol/field evidence
export const requiredUnknownPolicies = (binding) => {
  const policies = [];
  // classify every exact occurrence independently
  for (const occurrence of binding.unknownOccurrences) {
    // preserve the double-validated renderer snapshot boundary
    if (SNAPSHOT_UNKNOWN_OCCURRENCES.has(occurrence.id)) {
      policies.push({
        construct: "unknown",
        direction: "input",
        evidence: [
          "client/entry-server.tsx#renderPublicSsrDocument",
          "shared/lib/ssrValidation.ts#assertPublicSsrSnapshot",
          "tests/shared/ssr-policy.test.ts",
        ],
        occurrenceId: occurrence.id,
        owner: "rust-backend-contracts",
        policy: "unvalidated-public-ssr-snapshot",
        symbolEvidence: [
          occurrence.id,
          "shared/lib/ssrValidation.ts#assertPublicSsrSnapshot",
        ],
        targetDomain: "UnvalidatedJson<PublicSsrSnapshot>",
      });
      continue;
    }
    // preserve non-transport SEO cardinality semantics
    if (
      occurrence.id ===
      "shared/lib/seo.ts#SeoRouteTerminal.mates.[]:UnknownKeyword"
    ) {
      policies.push({
        construct: "unknown",
        direction: "nontransport",
        evidence: [
          "shared/lib/seo.ts#getRouteSeoMetadata",
          "tests/shared/route-wait-seo.test.ts",
        ],
        occurrenceId: occurrence.id,
        owner: "seo-contracts",
        policy: "seo-mates-cardinality-only",
        symbolEvidence: [occurrence.id, binding.id],
        targetDomain: "collection-cardinality-only",
      });
      continue;
    }
    // preserve the credential-redaction validator output as recursive JSON
    if (
      occurrence.id ===
      "shared/lib/fares.ts#validateRedactedWsdotFareFixture.return.<typeArg0>:UnknownKeyword"
    ) {
      policies.push({
        construct: "unknown",
        direction: "output",
        evidence: [
          "shared/lib/fares.ts#validateRedactedWsdotFareFixture",
          "tests/server/wsf-fares.test.ts",
        ],
        occurrenceId: occurrence.id,
        owner: "fare-contracts",
        policy: "redacted-json-validation-output",
        symbolEvidence: [occurrence.id, binding.id],
        targetDomain: "JsonValue-after-credential-scan",
      });
      continue;
    }
    // map only exact callable inputs to their validator boundary
    if (occurrence.direction === "input" && binding.meaning.containsCallable) {
      const scopes = new Set(
        requiredRetainedScopes(binding).map((scope) => scope.scope)
      );
      const owner = scopes.has("rust-manual-port")
        ? "rust-backend-port"
        : scopes.has("node-renderer")
          ? "node-ssr-renderer"
          : "browser-client";
      policies.push({
        construct: "unknown",
        direction: "input",
        evidence: [binding.id, ...requiredBindingTestEvidence(binding)],
        occurrenceId: occurrence.id,
        owner,
        policy: "callable-boundary-input",
        symbolEvidence: [occurrence.id, binding.id],
        targetDomain: `RuntimeCandidate<${binding.id}>`,
      });
    }
  }
  return policies;
};

// define exact library mapping policy by binding role
export const requiredLibraryMapping = (binding, construct) => {
  const retainedScopeNames = new Set(
    requiredRetainedScopes(binding).map((scope) => scope.scope)
  );
  const callableOwner = retainedScopeNames.has("rust-manual-port")
    ? "rust-backend-port"
    : retainedScopeNames.has("node-renderer")
      ? "node-ssr-renderer"
      : "browser-client";
  const common = {
    construct,
    evidence: [binding.id, ...requiredBindingTestEvidence(binding)],
    occurrenceId: null,
    symbolEvidence: [binding.id],
  };
  // keep the renderer Promise boundary explicit
  if (
    construct === "Promise" &&
    bindingDeclarationIds(binding).some((id) =>
      id.startsWith(
        "shared/contracts/ssrRenderer.ts#InterfaceDeclaration:PublicSsrRendererArtifact@"
      )
    )
  ) {
    return {
      ...common,
      direction: "return",
      owner: "node-ssr-renderer",
      policy: "renderer-callable-promise",
      targetDomain: "NodeRendererPromise",
    };
  }
  // callable library types remain TypeScript implementation boundaries
  if (
    binding.meaning.containsCallable ||
    binding.review?.classification === "node-only-callable"
  ) {
    const targetDomains = {
      Buffer: "NodeBuffer",
      Date: "JavaScriptDateInstant",
      LuxonDateTime: "LuxonZonedDateTime",
      Promise: "AsyncResult",
      React: "TypeScriptReactImplementation",
      URL: "ParsedUrl",
      Uint8Array: "ByteArray",
    };
    return {
      ...common,
      direction: "type-boundary",
      owner: callableOwner,
      policy: "callable-library-boundary",
      targetDomain: targetDomains[construct],
    };
  }
  // map Luxon values as zone-bearing instants
  if (construct === "LuxonDateTime") {
    return {
      ...common,
      direction: "data",
      owner: "rust-backend-contracts",
      policy: "luxon-zoned-datetime",
      targetDomain: "LuxonZonedDateTime",
    };
  }
  // map JavaScript Date values as instants
  if (construct === "Date") {
    return {
      ...common,
      direction: "data",
      owner: "rust-backend-contracts",
      policy: "javascript-date-instant",
      targetDomain: "JavaScriptDateInstant",
    };
  }
  return {
    ...common,
    direction: "data",
    owner: "rust-backend-contracts",
    policy: "callable-library-boundary",
    targetDomain: `ReviewedLibraryType<${construct}>`,
  };
};

// define the exact callable-any nondata exception
export const requiredAnyMapping = (binding) => {
  const scopes = new Set(
    requiredRetainedScopes(binding).map((scope) => scope.scope)
  );
  const owner = scopes.has("rust-manual-port")
    ? "rust-backend-port"
    : scopes.has("node-renderer")
      ? "node-ssr-renderer"
      : "browser-client";
  return {
    construct: "any",
    direction: "callable",
    evidence: [binding.id, ...requiredBindingTestEvidence(binding)],
    occurrenceId: null,
    owner,
    policy: "callable-nondata-exception",
    symbolEvidence: [binding.id],
    targetDomain: `TypeScriptCallableAny<${binding.id}>`,
  };
};

// expose the reviewed computed-data contract without source-shape guesses
export const requiredComputedDataPolicy = (binding) => {
  const policy = COMPUTED_DATA_POLICIES.get(binding.id);
  // return no mapping for literal or unreviewed executable data
  if (!policy) return null;
  const symbolEvidence = policy.evidence.filter((item) =>
    item.startsWith("shared/")
  );
  return {
    construct: "computedInitializer",
    direction: "build",
    evidence: policy.evidence,
    occurrenceId: null,
    owner: "rust-backend-contracts",
    policy: policy.policy,
    symbolEvidence,
    targetDomain: policy.targetDomain,
  };
};

// derive the only compatible reviewed class for a supported shape
export const expectedClassification = (binding) => {
  // retain only reviewed renderer exceptions in Node
  if (NODE_ONLY_BINDINGS.has(binding.id)) {
    return "node-only-callable";
  }
  // require manual Rust ownership for other callable behavior
  if (binding.meaning.containsCallable) {
    return "executable-nondata";
  }
  const requiresMapping = binding.constructFlags.some(
    (construct) =>
      construct === "any" ||
      construct === "unknown" ||
      LIBRARY_CONSTRUCTS.has(construct)
  );
  // reserve explicit mappings for actual semantic/library boundaries
  if (requiresMapping) {
    return "explicit-semantic-library-mapping";
  }
  return "generated-data";
};

// derive the required implementation ownership action
export const expectedImplementationAction = (
  classification,
  retainedScopes = []
) => {
  // bind each supported class to one implementation lane
  if (classification === "generated-data") return "generate-rust-data";
  if (classification === "explicit-semantic-library-mapping") {
    return "generate-rust-data-with-mapping";
  }
  if (classification === "executable-nondata") {
    const scopes = new Set(retainedScopes.map((scope) => scope.scope));
    // preserve dual/multi-runtime ownership explicitly
    if (scopes.size > 1) return "retain-multiple-scopes";
    if (scopes.has("browser-client")) return "retain-browser-client";
    if (scopes.has("node-renderer")) return "node-renderer-only";
    return "manual-rust-port";
  }
  if (classification === "node-only-callable") return "node-renderer-only";
  return "unsupported";
};

// compare evidence arrays as exact identities
const sameEvidence = (left = [], right = []) =>
  JSON.stringify([...left].sort(compareText)) ===
  JSON.stringify([...right].sort(compareText));

// compare one full mapping registry contract
const sameMappingContract = (left, right) =>
  left.construct === right.construct &&
  left.direction === right.direction &&
  left.occurrenceId === right.occurrenceId &&
  left.owner === right.owner &&
  left.policy === right.policy &&
  left.targetDomain === right.targetDomain &&
  sameEvidence(left.evidence, right.evidence) &&
  sameEvidence(left.symbolEvidence, right.symbolEvidence);

// resolve the repository file portion of evidence identity
const evidenceFile = (evidence) => evidence.split("#", 1)[0];

// validate referenced source/test evidence exists in this root
const validateEvidenceFiles = (
  repositoryRoot,
  ownerId,
  evidence,
  errors,
  validSymbolEvidence = new Set()
) => {
  // validate every exact evidence identity
  for (const identity of evidence ?? []) {
    const filePath = evidenceFile(identity);
    // reject missing source and test evidence
    const absolutePath = path.join(repositoryRoot, filePath);
    if (!fs.existsSync(absolutePath)) {
      errors.push(`Missing evidence for ${ownerId}: ${identity}.`);
      continue;
    }
    const symbolIdentity = identity.includes("#")
      ? identity.slice(identity.indexOf("#") + 1)
      : null;
    // validate non-inventory symbol/test anchors against source bytes
    if (
      symbolIdentity &&
      !validSymbolEvidence.has(identity) &&
      !fs.readFileSync(absolutePath, "utf8").includes(symbolIdentity)
    ) {
      errors.push(`Missing evidence identity for ${ownerId}: ${identity}.`);
    }
  }
};

// validate exhaustive review coverage and mapping contracts
export const validateSharedInventory = (
  inventory,
  previous = null,
  repositoryRoot = process.cwd()
) => {
  const errors = [];
  const bindingDuplicates = duplicateIds(
    previous?.bindings ?? inventory.bindings
  );
  const rawDuplicates = duplicateIds(previous?.rawJson ?? inventory.rawJson);
  const sourceDuplicates = duplicateIds(
    previous?.sourceFiles ?? inventory.sourceFiles
  );
  // reject duplicate reviewed rows
  if (bindingDuplicates.length > 0)
    errors.push(`Duplicate binding ids: ${bindingDuplicates.join(", ")}`);
  if (rawDuplicates.length > 0)
    errors.push(`Duplicate raw JSON ids: ${rawDuplicates.join(", ")}`);
  if (sourceDuplicates.length > 0)
    errors.push(`Duplicate source file ids: ${sourceDuplicates.join(", ")}`);
  const currentBindingIds = new Set(inventory.bindings.map((item) => item.id));
  const previousBindingIds = new Set(
    (previous?.bindings ?? []).map((item) => item.id)
  );
  const currentRawIds = new Set(inventory.rawJson.map((item) => item.id));
  const previousRawIds = new Set(
    (previous?.rawJson ?? []).map((item) => item.id)
  );
  const currentSourceIds = new Set(
    inventory.sourceFiles.map((item) => item.id)
  );
  const previousSourceIds = new Set(
    (previous?.sourceFiles ?? []).map((item) => item.id)
  );
  // detect additions and removals before review merging
  if (previous) {
    const missingBindings = [...currentBindingIds]
      .filter((id) => !previousBindingIds.has(id))
      .sort(compareText);
    const extraBindings = [...previousBindingIds]
      .filter((id) => !currentBindingIds.has(id))
      .sort(compareText);
    const missingRaw = [...currentRawIds]
      .filter((id) => !previousRawIds.has(id))
      .sort(compareText);
    const extraRaw = [...previousRawIds]
      .filter((id) => !currentRawIds.has(id))
      .sort(compareText);
    const missingSources = [...currentSourceIds]
      .filter((id) => !previousSourceIds.has(id))
      .sort(compareText);
    const extraSources = [...previousSourceIds]
      .filter((id) => !currentSourceIds.has(id))
      .sort(compareText);
    if (missingBindings.length > 0)
      errors.push(`New unreviewed bindings: ${missingBindings.join(", ")}`);
    if (extraBindings.length > 0)
      errors.push(
        `Removed or renamed bindings still in inventory: ${extraBindings.join(", ")}`
      );
    if (missingRaw.length > 0)
      errors.push(`New unreviewed raw JSON files: ${missingRaw.join(", ")}`);
    if (extraRaw.length > 0)
      errors.push(
        `Removed or renamed raw JSON files still in inventory: ${extraRaw.join(", ")}`
      );
    if (missingSources.length > 0)
      errors.push(`New unreviewed source files: ${missingSources.join(", ")}`);
    if (extraSources.length > 0)
      errors.push(
        `Removed or renamed source files still in inventory: ${extraSources.join(", ")}`
      );
  }
  const validSymbolEvidence = new Set(inventory.bindings.map((item) => item.id));
  // admit only discovered occurrence ids as field-level evidence
  for (const binding of inventory.bindings) {
    // register every compiler-discovered unknown occurrence
    for (const occurrence of binding.unknownOccurrences) {
      validSymbolEvidence.add(occurrence.id);
    }
  }
  // validate every binding review
  for (const binding of inventory.bindings) {
    const review = binding.review;
    // require a separately reviewed classification row
    if (!review?.classification) {
      errors.push(
        `Unclassified binding ${binding.id}; run --update, then add owner/reason/test evidence and an approved classification.`
      );
      continue;
    }
    // reject unknown classifications
    if (!REVIEW_CLASSIFICATIONS.has(review.classification)) {
      errors.push(
        `Invalid classification for ${binding.id}: ${review.classification}`
      );
    }
    const expected = expectedClassification(binding);
    // reject stale classifications after a binding changes shape
    if (
      review.classification !== "unsupported-build-failure" &&
      review.classification !== expected
    ) {
      errors.push(
        `Stale classification for ${binding.id}: ${review.classification}; discovered shape requires ${expected}.`
      );
    }
    // keep unsupported rows as actionable build failures
    if (review.classification === "unsupported-build-failure") {
      errors.push(
        `Unsupported binding ${binding.id}: ${review.reason ?? "no remediation guidance recorded"}`
      );
    }
    if (!review.owner || !review.reason || review.testEvidence.length === 0) {
      errors.push(
        `Incomplete review evidence for ${binding.id}; owner, reason, and testEvidence are required.`
      );
    }
    const requiredScopes = requiredRetainedScopes(binding);
    const actualScopes = review.retainedScopes ?? [];
    // require exact nonexclusive retention scope evidence
    if (
      JSON.stringify(actualScopes) !==
      JSON.stringify(
        requiredScopes.map((scope) => ({
          evidence: [...scope.evidence].sort(compareText),
          scope: scope.scope,
        }))
      )
    ) {
      errors.push(
        `Invalid retained scopes for ${binding.id}; reviewed scopes and source evidence must match actual usage/architecture.`
      );
    }
    const requiredTests = requiredBindingTestEvidence(binding);
    // require exact behavioral or honest inventory test evidence
    if (!sameEvidence(review.testEvidence, requiredTests)) {
      errors.push(
        `Invalid review test evidence for ${binding.id}; expected ${requiredTests.join(", ")}.`
      );
    }
    validateEvidenceFiles(
      repositoryRoot,
      `${binding.id} review`,
      review.testEvidence,
      errors,
      validSymbolEvidence
    );
    // validate every retained scope source identity
    for (const scope of actualScopes) {
      validateEvidenceFiles(
        repositoryRoot,
        `${binding.id} ${scope.scope}`,
        scope.evidence,
        errors,
        validSymbolEvidence
      );
    }
    const expectedAction = expectedImplementationAction(
      review.classification,
      requiredScopes
    );
    const expectedImplementationEvidence = requiredImplementationEvidence(
      binding
    );
    // require explicit implementation ownership for every binding
    if (
      !review.implementation ||
      !IMPLEMENTATION_ACTIONS.has(review.implementation.action) ||
      review.implementation.action !== expectedAction ||
      !sameEvidence(
        review.implementation.evidence,
        expectedImplementationEvidence
      )
    ) {
      errors.push(
        `Invalid implementation disposition for ${binding.id}; ${review.classification} requires ${expectedAction} with evidence.`
      );
    }
    validateEvidenceFiles(
      repositoryRoot,
      `${binding.id} implementation`,
      review.implementation?.evidence,
      errors,
      validSymbolEvidence
    );
    const mappings = review.semanticMappings;
    // reject empty semantic mapping classes
    if (
      review.classification === "explicit-semantic-library-mapping" &&
      mappings.length === 0
    ) {
      errors.push(`Explicit mapping ${binding.id} requires a precise mapping.`);
    }
    // reject broad or invented mapping policy labels
    for (const mapping of mappings) {
      if (
        !ALLOWED_MAPPING_POLICIES.has(mapping.policy) ||
        !mapping.construct ||
        (mapping.evidence ?? []).length === 0 ||
        !mapping.evidence.some((item) => item.startsWith("tests/")) ||
        !mapping.owner ||
        !mapping.targetDomain ||
        (mapping.symbolEvidence ?? []).length === 0
      ) {
        errors.push(
          `Invalid semantic mapping for ${binding.id}: ${mapping.construct ?? "<missing>"}/${mapping.policy ?? "<missing>"}`
        );
      }
      // reject stale mappings after type constructs disappear
      if (
        mapping.construct &&
        mapping.construct !== "computedInitializer" &&
        !binding.constructFlags.includes(mapping.construct)
      ) {
        errors.push(
          `Stale semantic mapping for ${binding.id}: ${mapping.construct} is no longer present.`
        );
      }
      // reject invented symbol and field evidence
      for (const symbol of mapping.symbolEvidence ?? []) {
        if (!validSymbolEvidence.has(symbol)) {
          errors.push(
            `Unresolvable symbol evidence for ${binding.id}: ${symbol}.`
          );
        }
      }
      validateEvidenceFiles(
        repositoryRoot,
        `${binding.id} ${mapping.policy ?? "mapping"}`,
        mapping.evidence,
        errors,
        validSymbolEvidence
      );
    }
    const requiredMappings = [];
    // register the exact callable-any policy
    if (
      binding.constructFlags.includes("any") &&
      binding.meaning.containsCallable
    ) {
      requiredMappings.push(requiredAnyMapping(binding));
    }
    // register every exact unknown occurrence policy
    requiredMappings.push(...requiredUnknownPolicies(binding));
    // register every exact library mapping policy
    for (const construct of binding.constructFlags.filter((item) =>
      LIBRARY_CONSTRUCTS.has(item)
    )) {
      requiredMappings.push(requiredLibraryMapping(binding, construct));
    }
    const requiredComputed = requiredComputedDataPolicy(binding);
    // register reviewed computed canonical data extraction
    if (requiredComputed) requiredMappings.push(requiredComputed);
    // require complete registry identity without cosmetic evidence swaps
    if (
      mappings.length !== requiredMappings.length ||
      requiredMappings.some(
        (required) =>
          mappings.filter((mapping) => sameMappingContract(mapping, required))
            .length !== 1
      )
    ) {
      errors.push(
        `Semantic mapping evidence mismatch for ${binding.id}; every required policy, owner, source/test identity, and symbol must match its registry.`
      );
    }
    const policies = new Set(mappings.map((mapping) => mapping.policy));
    // require explicit any exceptions and reject data any
    if (binding.constructFlags.includes("any")) {
      if (
        !binding.meaning.containsCallable ||
        review.classification === "generated-data" ||
        review.classification === "explicit-semantic-library-mapping"
      ) {
        errors.push(
          `Unsupported data any in ${binding.id}; replace it with a concrete data domain before P4.`
        );
      } else if (!policies.has("callable-nondata-exception")) {
        errors.push(
          `Callable any in ${binding.id} requires the callable-nondata-exception policy and evidence.`
        );
      } else {
        const anyMappings = mappings.filter(
          (mapping) => mapping.construct === "any"
        );
        const expectedTarget = `TypeScriptCallableAny<${binding.id}>`;
        const requiredAny = requiredAnyMapping(binding);
        const exact = anyMappings.filter(
          (mapping) =>
            mapping.direction === "callable" &&
            mapping.owner === requiredAny.owner &&
            mapping.policy === "callable-nondata-exception" &&
            mapping.targetDomain === expectedTarget &&
            (mapping.symbolEvidence ?? []).includes(binding.id)
        );
        // reject broad callable-any exceptions
        if (anyMappings.length !== 1 || exact.length !== 1) {
          errors.push(
            `Callable any in ${binding.id} requires one exact ${expectedTarget} exception mapping.`
          );
        }
      }
    }
    // require exact unknown policies rather than opaque JSON
    if (binding.constructFlags.includes("unknown")) {
      const required = requiredUnknownPolicies(binding);
      const unknownMappings = mappings.filter(
        (mapping) => mapping.construct === "unknown"
      );
      if (
        required.length !== binding.unknownOccurrences.length ||
        required.length === 0
      ) {
        errors.push(
          `Unmapped unknown occurrence in ${binding.id}; record each exact field/argument/return direction, target domain, and symbol evidence.`
        );
      }
      // enforce every source-backed policy
      for (const policy of required) {
        const matching = unknownMappings.filter(
          (mapping) =>
            mapping.occurrenceId === policy.occurrenceId &&
            mapping.direction === policy.direction &&
            mapping.owner === policy.owner &&
            mapping.policy === policy.policy &&
            mapping.targetDomain === policy.targetDomain &&
            policy.symbolEvidence.every((symbol) =>
              (mapping.symbolEvidence ?? []).includes(symbol)
            )
        );
        if (matching.length !== 1) {
          errors.push(
            `Unknown occurrence ${policy.occurrenceId} in ${binding.id} requires ${policy.policy}/${policy.direction}/${policy.targetDomain}.`
          );
        }
      }
      // reject extra or duplicate unknown mappings
      if (unknownMappings.length !== required.length) {
        errors.push(
          `Unknown mappings for ${binding.id} must match its ${required.length} discovered occurrence(s) exactly.`
        );
      }
    }
    const computedPolicy = requiredComputedDataPolicy(binding);
    // require reviewed extraction for computed canonical data
    if (binding.executableInitializer && !binding.meaning.containsCallable) {
      const matching = computedPolicy
        ? mappings.some(
            (mapping) =>
              mapping.construct === "computedInitializer" &&
              mapping.policy === computedPolicy.policy &&
              mapping.direction === computedPolicy.direction &&
              mapping.owner === computedPolicy.owner &&
              mapping.targetDomain === computedPolicy.targetDomain &&
              computedPolicy.symbolEvidence.every((symbol) =>
                (mapping.symbolEvidence ?? []).includes(symbol)
              )
          )
        : false;
      if (!matching) {
        errors.push(
          `Computed canonical data ${binding.id} requires a reviewed pure extraction/parity mapping.`
        );
      }
    }
    // require explicit handling for every library construct
    for (const construct of binding.constructFlags.filter((item) =>
      LIBRARY_CONSTRUCTS.has(item)
    )) {
      const required = requiredLibraryMapping(binding, construct);
      const matching = mappings.some(
        (mapping) =>
          mapping.construct === construct &&
          mapping.direction === required.direction &&
          mapping.owner === required.owner &&
          mapping.policy === required.policy &&
          mapping.targetDomain === required.targetDomain &&
          (mapping.symbolEvidence ?? []).includes(binding.id)
      );
      if (!matching) {
        errors.push(
          `${construct} in ${binding.id} requires ${required.policy}/${required.targetDomain} with source/test evidence.`
        );
      }
    }
  }
  // validate every source-file review independently of exports
  for (const item of inventory.sourceFiles) {
    const review = item.review;
    if (!review?.classification) {
      errors.push(
        `Unclassified source file ${item.id}; zero-export and private-only sources require explicit review.`
      );
      continue;
    }
    if (review.classification !== "typescript-source") {
      errors.push(
        `Invalid source file classification for ${item.id}: ${review.classification}`
      );
    }
    if (!review.owner || !review.reason || review.testEvidence.length === 0) {
      errors.push(`Incomplete source file review evidence for ${item.id}.`);
    }
    validateEvidenceFiles(
      repositoryRoot,
      `${item.id} source review`,
      review.testEvidence,
      errors
    );
  }
  // validate every raw JSON review
  for (const item of inventory.rawJson) {
    const review = item.review;
    if (!review?.classification) {
      errors.push(
        `Unclassified raw JSON ${item.id}; classify it explicitly as data, fixture, or config.`
      );
      continue;
    }
    if (!["config", "data", "fixture"].includes(review.classification)) {
      errors.push(
        `Invalid raw JSON classification for ${item.id}: ${review.classification}`
      );
    }
    if (!review.owner || !review.reason || review.testEvidence.length === 0) {
      errors.push(`Incomplete raw JSON review evidence for ${item.id}.`);
    }
    validateEvidenceFiles(
      repositoryRoot,
      `${item.id} raw JSON review`,
      review.testEvidence,
      errors
    );
  }
  return errors;
};

// render canonical inventory bytes
export const renderSharedInventory = (inventory) =>
  `${JSON.stringify(inventory, null, 2)}\n`;

// render human-readable inventory guidance and live counts
export const renderSharedInventoryDocumentation = (inventory) => {
  const bindingRows = Object.entries(inventory.counts.classification)
    .map(([classification, count]) => `| \`${classification}\` | ${count} |`)
    .join("\n");
  const rawRows = inventory.rawJson
    .map(
      (item) =>
        `| \`${item.id}\` | \`${item.review?.classification ?? "unclassified"}\` | ${item.review?.reason ?? "review required"} |`
    )
    .join("\n");
  return `# Shared contract inventory

This P2 inventory is a filesystem-first, TypeScript-compiler view of every TypeScript source and raw JSON file under \`shared/**\`. It never executes or imports a shared runtime module. The canonical machine artifact is [\`shared-contract-inventory.json\`](./shared-contract-inventory.json), whose content hash is \`${inventory.contentHash}\`.

## Coverage

- TypeScript sources: **${inventory.counts.sourceFiles}**
- effective export bindings: **${inventory.counts.bindings}**
- canonical declarations: **${inventory.counts.canonicalDeclarations.total}**
- value bindings: **${inventory.counts.valueBindings.total}** (${inventory.counts.valueBindings.callable} callable, ${inventory.counts.valueBindings.noncallable} non-callable)
- raw JSON/config files: **${inventory.counts.rawJson}**
- TypeScript compiler: **${inventory.compiler.typescriptVersion}**, using \`${inventory.compiler.config}\` with all discovered shared source paths as roots

The inventory includes zero-export files, named/default/alias/star/namespace re-exports, merged declarations, construct/call signatures, and reachable private/shared declarations. IDs and declaration tuples are repository-relative; no TypeScript internal symbol IDs or absolute paths are persisted. Shared symlinks are rejected and never followed.

## Review classes

| classification | bindings |
| --- | ---: |
${bindingRows}

- \`generated-data\`: an ordinary type/data declaration owned by P4 generation. The six reviewed computed canonical exports remain generated data through exact extraction/parity mappings; \`executableInitializer\` is a discovery fact, not a discard disposition.
- \`explicit-semantic-library-mapping\`: a non-callable type/data surface whose exact field or library construct requires the recorded source-backed P4 mapping.
- \`node-only-callable\`: only reviewed pure SSR renderer/React/stream bindings retained in the Node renderer, including document assembly and snapshot serialization.
- \`executable-nondata\`: shared callable behavior with nonexclusive \`browser-client\`, \`node-renderer\`, and/or \`rust-manual-port\` scopes from actual imports and the approved target architecture; it is not silently retained as a Node backend fallback.
- \`unsupported-build-failure\`: an intentional hard stop with remediation. Any row in this class fails \`--check\`.

Discovery and review are separate. Source files have their own review set, so a zero-export or private-only source cannot pass by adding no binding. Callable retained scopes are reviewed after discovery and may be dual-scope: browser imports retain client behavior, server imports carry planned Rust parity, and only the audited pure renderer path stays in Node. Every mapping, implementation, scope, and test evidence identity must match its registry and resolve to an existing source/test symbol. \`--update\` merges existing reviews by stable ID, adds new bindings/files with null review, removes stale discovered rows, writes the result, and still fails until every new row is reviewed. \`--check\` fails for missing, extra, duplicate, renamed, unclassified, invalid, or unsupported rows and for byte/hash drift.

## Semantic mapping contracts for P4

P2 records source-backed mapping contracts; it does not generate Rust declarations or claim P4's serializers exist.

- Each renderer snapshot occurrence maps exactly to \`UnvalidatedJson<PublicSsrSnapshot>\`, never generic opaque JSON. P4 still owes the typed recursive wire codec/parity boundary; the current Node boundary is the actual \`assertPublicSsrSnapshot\` export used by \`renderPublicSsrDocument\` and document serialization.
- open \`UserMetadata\`/\`CurrentUser\` values retain recursively JSON-compatible Auth0 object semantics through \`JsonObject\`; no current recursive runtime validator is claimed. \`UserUpdatePayload\` separately models only sanitized consumed fields, while \`sanitizeUserUpdate\` continues to ignore raw HTTP extras/invalid values. Account-deletion raw input extras remain ignored, while its output is exactly \`{ status: "complete" }\`.
- \`PublicApiOperation.requestExample\` uses the canonical recursive JSON domain for the concrete source-owned examples in the unchanged \`publicApiOperations\` manifest, evidenced by OpenAPI and JSON-contract tests.
- \`SeoMetadata.schema\` uses the recursive JSON domain produced by the existing shared constructors and client leaderboard constructor; no invented closed schema is claimed. \`SeoRouteTerminal.mates\` retains its exact non-transport, cardinality-only \`unknown[]\` exception.
- callable \`unknown\` is a boundary input requiring validator evidence. Callable \`any\` is allowed only through the explicit non-data exception; data \`any\` is unsupported.
- binding-scoped \`RuntimeCandidate<path#binding>\` labels are inventory tracking identities only; P4 must not emit them as Rust or wire types.
- \`Date\`, Luxon \`DateTime\`, React, \`Promise\`, \`Uint8Array\`, \`URL\`, and \`Buffer\` are explicitly mapped or retained behind a callable boundary per binding.
- numeric P4 decisions remain field/domain driven rather than a global \`number\` guess: \`ssrValidation.ts\` proves finite JSON numbers and ISO/calendar checks; \`leaderboardAutomaticContracts.ts\` proves uint32, safe-integer, E7, byte, and millisecond bounds; \`leaderboardAutomaticClock.ts\` proves safe monotonic/server/wall milliseconds; \`fares.ts\` proves positive-integer/non-negative finite fare domains; and \`alertSubscriptions.ts\` proves weekday/time seconds plus regex-only alert dates. Exact optionality comes from AST question tokens because \`exactOptionalPropertyTypes\` is disabled.
- Pacific 03:00/15:00 and DST behavior remains source/test evidence in \`ssrRefreshWindow.ts\`, \`ssrSailingDay.ts\`, and their tests; P2 does not relabel date-only strings as instants.

## Raw JSON

| path | classification | review reason |
| --- | --- | --- |
${rawRows}

Raw JSON discovery has no directory allowlist. Every current file, including \`shared/tsconfig.json\`, has a reviewed data/fixture/config row; a new JSON file is added unclassified and fails review.

## Commands

\`node scripts/inventory-shared-types.mjs --check\` is the default and makes no changes. \`node scripts/inventory-shared-types.mjs --update\` refreshes discovery while preserving same-ID review decisions; it exits unsuccessfully when review work remains.
`;
};

// parse the small CLI surface
const parseArguments = (argumentsList) => {
  const options = {
    documentationPath: DEFAULT_DOCUMENTATION_PATH,
    inventoryPath: DEFAULT_INVENTORY_PATH,
    mode: "check",
    repositoryRoot: process.cwd(),
  };
  // parse every explicit option
  for (let index = 0; index < argumentsList.length; index += 1) {
    const argument = argumentsList[index];
    if (argument === "--check") options.mode = "check";
    else if (argument === "--update") options.mode = "update";
    else if (argument === "--root")
      options.repositoryRoot = argumentsList[++index];
    else if (argument === "--inventory")
      options.inventoryPath = argumentsList[++index];
    else if (argument === "--docs")
      options.documentationPath = argumentsList[++index];
    else throw new Error(`Unknown argument: ${argument}`);
  }
  return options;
};

// read the prior reviewed artifact when present
const readInventory = (filePath) => {
  // return no prior review on first update
  if (!fs.existsSync(filePath)) return null;
  return JSON.parse(fs.readFileSync(filePath, "utf8"));
};

// run check/update against one repository root
export const runSharedInventory = ({
  documentationPath = DEFAULT_DOCUMENTATION_PATH,
  inventoryPath = DEFAULT_INVENTORY_PATH,
  mode = "check",
  repositoryRoot = process.cwd(),
} = {}) => {
  const root = path.resolve(repositoryRoot);
  const inventoryFile = path.resolve(root, inventoryPath);
  const documentationFile = path.resolve(root, documentationPath);
  const previous = readInventory(inventoryFile);
  const discovered = discoverSharedInventory(root);
  const inventory = mergeInventoryReviews(discovered, previous);
  const errors = validateSharedInventory(inventory, previous, root);
  const inventoryBytes = renderSharedInventory(inventory);
  const documentationBytes = renderSharedInventoryDocumentation(inventory);
  // update deterministic artifacts before reporting pending review work
  if (mode === "update") {
    fs.mkdirSync(path.dirname(inventoryFile), { recursive: true });
    fs.mkdirSync(path.dirname(documentationFile), { recursive: true });
    fs.writeFileSync(inventoryFile, inventoryBytes);
    fs.writeFileSync(documentationFile, documentationBytes);
  } else {
    // require both canonical artifacts in check mode
    if (!previous)
      errors.push(
        `Missing inventory artifact: ${repositoryPath(root, inventoryFile)}`
      );
    if (!fs.existsSync(documentationFile))
      errors.push(
        `Missing inventory documentation: ${repositoryPath(root, documentationFile)}`
      );
    // reject byte drift separately from review errors
    if (previous && fs.readFileSync(inventoryFile, "utf8") !== inventoryBytes) {
      errors.push(
        `Inventory bytes are stale: ${repositoryPath(root, inventoryFile)}; run --update and review the diff.`
      );
    }
    if (
      fs.existsSync(documentationFile) &&
      fs.readFileSync(documentationFile, "utf8") !== documentationBytes
    ) {
      errors.push(
        `Inventory documentation is stale: ${repositoryPath(root, documentationFile)}; run --update.`
      );
    }
  }
  return { documentationBytes, errors, inventory, inventoryBytes };
};

// direct execution guard
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const result = runSharedInventory(parseArguments(process.argv.slice(2)));
    // fail after update when review or unsupported work remains
    if (result.errors.length > 0) {
      throw new Error(
        `Shared contract inventory failed:\n- ${result.errors.join("\n- ")}`
      );
    }
    process.stdout.write(
      `${JSON.stringify({
        bindings: result.inventory.counts.bindings,
        contentHash: result.inventory.contentHash,
        rawJson: result.inventory.counts.rawJson,
        sourceFiles: result.inventory.counts.sourceFiles,
      })}\n`
    );
  } catch (error) {
    process.stderr.write(
      `${error instanceof Error ? error.message : String(error)}\n`
    );
    process.exitCode = 1;
  }
}
