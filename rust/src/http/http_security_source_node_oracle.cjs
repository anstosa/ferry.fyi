"use strict";

// evaluate the production security middleware with its pure document policy
function compileHttpSecurity(source, declaration, compile) {
  const documents = source("shared/lib/ticketDocumentPolicy.ts");
  const security = source("server/lib/httpSecurity.ts");
  const documentNames = [
    "getPrivateTicketDocumentPath",
    "PRIVATE_TICKET_FRAME_HEADERS",
    "needsPrivateTicketFrameHeaders",
    "needsPrivateTicketNoindex"
  ];
  const securityNames = [
    "asReportUri",
    "buildCspReportOnlyPolicy",
    "createHttpSecurityMiddleware"
  ];
  return compile(
    [
      ...documentNames.map((name) => declaration(documents, name)),
      ...securityNames.map((name) => declaration(security, name)),
      "exports.asReportUri = asReportUri;"
    ].join("\n"),
    { process: { env: Object.freeze({}) }, URL }
  );
}

module.exports = { compileHttpSecurity };
