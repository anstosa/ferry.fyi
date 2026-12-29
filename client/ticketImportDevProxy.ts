import fs from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import https from "node:https";
import tls from "node:tls";

import type { ProxyOptions } from "vite";

// keep native mail custody, account deletion and device notifications on the same dev owner
export const ticketImportDevProxy = (
  env: NodeJS.ProcessEnv = process.env
): Record<string, ProxyOptions> => {
  const target = env.VITE_TICKET_IMPORT_PROXY_TARGET;
  // preserve ordinary development when the native lane is absent
  if (!target) {
    return {};
  }
  const url = new URL(target);
  // never turn this opt-in into an arbitrary proxy or disable tls verification
  if (
    env.BASE_URL !== "https://dev.ferry.fyi" ||
    url.protocol !== "https:" ||
    url.hostname !== "127.0.0.1" ||
    !url.port ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash ||
    !env.VITE_TICKET_IMPORT_PROXY_CA
  ) {
    throw new Error("invalid native ticket import development proxy");
  }
  // catch express case aliases before they reach the compatibility owner
  const pattern =
    "^/api/(?:user(?:/|\\?|$)|integrations/ticket-email(?:/|\\?|$)|admin/users(?:/|\\?|$)|notifications(?:/|\\?|$))".replace(
      /[a-z]/gu,
      (letter) => `[${letter}${letter.toUpperCase()}]`
    );
  const pdfPattern = "^/api/tickets/import-pdf-v1(?:\\?|$)";
  const options: ProxyOptions = {
    target: url.origin,
    agent: new https.Agent({
      ca: fs.readFileSync(env.VITE_TICKET_IMPORT_PROXY_CA),
      rejectUnauthorized: true,
      // verify the fixed loopback target rather than the forwarded browser host
      checkServerIdentity: (_hostname, certificate) =>
        tls.checkServerIdentity(url.hostname, certificate),
    }),
    changeOrigin: false,
    headers: { host: "dev.ferry.fyi" },
    secure: true,
    timeout: 25000,
    proxyTimeout: 25000,
  };
  // extend the deadline only for the exact authenticated upload route
  return {
    [pattern]: options,
    [pdfPattern]: { ...options, timeout: 45000, proxyTimeout: 45000 },
  };
};

// reject old clients before forwarding their body to any native or Node owner
export const rejectLegacyTicketPdf = (
  request: IncomingMessage,
  response: ServerResponse,
  next: () => void
): void => {
  // match the retired endpoint including case aliases and an optional trailing slash
  if (!/^\/api\/tickets\/parse-pdf\/?(?:\?|$)/iu.test(request.url ?? "")) {
    next();
    return;
  }
  response.writeHead(410, {
    "Cache-Control": "no-store",
    "Content-Type": "application/json",
    Connection: "close",
  });
  response.end('{"body":{"error":"ticket_pdf_upload_upgrade_required"}}');
};
