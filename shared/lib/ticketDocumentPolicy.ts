// match only the two document routes, including browser-router path aliases
const getPrivateTicketDocumentPath = (
  pathname: string
): "/tickets" | "/ticket-email-erase" | undefined => {
  let decoded: string;
  try {
    decoded = decodeURIComponent(pathname);
  } catch {
    return undefined;
  }
  const normalized = decoded.replace(/\/+$/u, "").toLowerCase();
  return normalized === "/tickets" || normalized === "/ticket-email-erase"
    ? normalized
    : undefined;
};

export const PRIVATE_TICKET_FRAME_HEADERS = {
  "Content-Security-Policy": "frame-ancestors 'none'",
  "X-Frame-Options": "DENY",
} as const;

// enforce only on document reads, leaving api requests and login unaffected
export const needsPrivateTicketFrameHeaders = (
  method: string | undefined,
  pathname: string
): boolean =>
  (method === "GET" || method === "HEAD") &&
  getPrivateTicketDocumentPath(pathname) !== undefined;

// keep the public tickets page indexable while erasure links stay out of search
export const needsPrivateTicketNoindex = (
  method: string | undefined,
  pathname: string
): boolean =>
  needsPrivateTicketFrameHeaders(method, pathname) &&
  getPrivateTicketDocumentPath(pathname) === "/ticket-email-erase";
