import type { IncomingMessage, ServerResponse } from "node:http";

import {
  needsPrivateTicketFrameHeaders,
  needsPrivateTicketNoindex,
  PRIVATE_TICKET_FRAME_HEADERS,
} from "../shared/lib/ticketDocumentPolicy";

// deny embedding before a browser can run injected or application scripts
export const protectTicketDocuments = (
  request: IncomingMessage,
  response: ServerResponse,
  next: () => void
): void => {
  const [pathname = "/"] = (request.url ?? "/").split("?", 1);
  // add frame denial only to the private ticket documents
  if (needsPrivateTicketFrameHeaders(request.method, pathname)) {
    response.appendHeader(
      "Content-Security-Policy",
      PRIVATE_TICKET_FRAME_HEADERS["Content-Security-Policy"]
    );
    response.setHeader(
      "X-Frame-Options",
      PRIVATE_TICKET_FRAME_HEADERS["X-Frame-Options"]
    );
    // the public tickets page stays indexable
    if (needsPrivateTicketNoindex(request.method, pathname)) {
      response.setHeader("X-Robots-Tag", "noindex, nofollow");
    }
  }
  next();
};
