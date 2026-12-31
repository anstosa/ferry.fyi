const INBOX = "tickets@ferry.fyi";
const MAX_MESSAGE = 20 * 1024 * 1024;
const INGRESS_PATH = "/api/integrations/ticket-email";
const INGRESS_HOSTS = new Set(["ferry.fyi", "dev.ferry.fyi"]);
const PERMANENT = new Set([400, 413, 415, 422]);
const TEMPORARY = "Ticket receipt processing temporarily unavailable";
const REJECTED =
  "Ticket import failed. Forward the original Wave2Go email with its PDF attachments, or upload the PDF at https://ferry.fyi/tickets.";
const TOO_LARGE =
  "Ticket import failed. Email and attachments must total 20 MiB or less. Upload the PDF at https://ferry.fyi/tickets.";

// restrict the destination to the configured ferry fyi ingress
function destination(value) {
  let url;
  try {
    url = new URL(value);
  } catch {
    throw new Error(TEMPORARY);
  }
  // reject credentials redirects and any noncanonical ingress path
  if (
    url.protocol !== "https:" ||
    !INGRESS_HOSTS.has(url.hostname) ||
    url.username ||
    url.password ||
    url.port ||
    url.pathname !== INGRESS_PATH ||
    url.search ||
    url.hash
  ) {
    throw new Error(TEMPORARY);
  }
  return url.href;
}

export default {
  // keep browser traffic out of the email handler
  async email(message, env) {
    // allow only the named email routing destination
    if (message.to.toLowerCase() !== INBOX) {
      message.setReject(REJECTED);
      return;
    }
    // reject invalid or empty framing before forwarding
    if (!Number.isSafeInteger(message.rawSize) || message.rawSize <= 0) {
      message.setReject(REJECTED);
      return;
    }
    // explain the size limit before reading oversized mail
    if (message.rawSize > MAX_MESSAGE) {
      message.setReject(TOO_LARGE);
      return;
    }
    // do not inject invalid envelope metadata into HTTP headers
    if (
      typeof message.from !== "string" ||
      /[^\x20-\x7e]/u.test(message.from) ||
      message.from.length > 254
    ) {
      message.setReject(REJECTED);
      return;
    }
    const url = destination(env.TICKET_EMAIL_INGRESS_URL);
    const secret = env.TICKET_EMAIL_INGRESS_SECRET;
    // keep deployment failures retryable without exposing secrets
    if (typeof secret !== "string" || !/^[!-~]{32,512}$/u.test(secret)) {
      throw new Error(TEMPORARY);
    }
    let remaining = message.rawSize;
    let response;
    try {
      // stream unmodified bytes and refuse a mismatch with server size metadata
      const body = message.raw.pipeThrough(
        new TransformStream({
          // do not enqueue an oversized chunk
          transform(chunk, controller) {
            remaining -= chunk.byteLength;
            // reject oversized streams without admitting the excess
            if (remaining < 0) {
              throw new Error(TEMPORARY);
            }
            controller.enqueue(chunk);
          },
          // reject a truncated input before durable acceptance
          flush() {
            // fail the stream on a size mismatch
            if (remaining !== 0) {
              throw new Error(TEMPORARY);
            }
          },
        })
      );
      response = await fetch(url, {
        method: "POST",
        body,
        duplex: "half",
        // workers reject "error"; a 3xx falls through to the retryable failure below
        redirect: "manual",
        signal: AbortSignal.timeout(25_000),
        headers: {
          "content-type": "message/rfc822",
          "x-ferry-ticket-email-secret": secret,
          "x-ferry-ticket-email-from": message.from,
          "x-ferry-ticket-email-to": INBOX,
          "x-ferry-ticket-email-version": "1",
        },
      });
    } catch (error) {
      // log only the runtime error so retries can be diagnosed without mail data
      console.error(
        "ticket_email_ingress_unreachable",
        String(error?.name ?? "unknown"),
        String(error?.message ?? "").slice(0, 200)
      );
      throw new Error(TEMPORARY);
    }
    // never expose the private backend response
    void response.body?.cancel().catch(() => {});
    // only the durable acknowledgment permits normal smtp completion
    if (response.status === 202 && remaining === 0) {
      return;
    }
    // classify only known definitive application rejections as permanent
    if (PERMANENT.has(response.status)) {
      // retain a fixed failure category without logging message or sender data
      console.error("ticket_email_ingress_rejected", response.status);
      message.setReject(response.status === 413 ? TOO_LARGE : REJECTED);
      return;
    }
    console.error("ticket_email_ingress_status", response.status);
    throw new Error(TEMPORARY);
  },
};
