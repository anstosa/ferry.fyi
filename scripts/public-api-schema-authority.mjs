import path from "node:path";

import ts from "typescript";

export const ACCOUNT_EMAIL_VERIFICATION_SCHEMA_FILE =
  "accountEmailVerification.ts";

const SCHEMA_NAMES = new Set([
  "accountEmailVerificationCommandSchema",
  "accountEmailVerificationResultSchema",
  "accountEmailVerificationSchema",
]);

// resolve only the reviewed account schema constants for static evaluation
export function accountEmailVerificationSchemaInitializer(checker, node) {
  // leave other identifiers to the caller's closed literal validation
  if (!ts.isIdentifier(node) || !SCHEMA_NAMES.has(node.text)) return undefined;
  const binding = checker.getSymbolAtLocation(node);
  // admit a direct named import with matching canonical symbol identity
  if (!binding || !(binding.flags & ts.SymbolFlags.Alias)) return undefined;
  const symbol = checker.getAliasedSymbol(binding);
  const declaration = symbol.valueDeclaration;
  const file = path.resolve(
    path.dirname(node.getSourceFile().fileName),
    ACCOUNT_EMAIL_VERIFICATION_SCHEMA_FILE
  );
  // require one exported const object in the reviewed sibling module
  if (
    symbol.name !== node.text ||
    symbol.declarations?.length !== 1 ||
    !declaration ||
    !ts.isVariableDeclaration(declaration) ||
    path.resolve(declaration.getSourceFile().fileName) !== file ||
    !(declaration.parent.flags & ts.NodeFlags.Const) ||
    !declaration.parent.parent.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    ) ||
    !declaration.initializer ||
    !ts.isObjectLiteralExpression(declaration.initializer)
  ) {
    return undefined;
  }
  return declaration.initializer;
}
