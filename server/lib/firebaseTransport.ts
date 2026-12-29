import { request } from "node:https";
import { TLSSocket } from "node:tls";

const TIMEOUT_MS = 5000;
const MAX_RESPONSE_BYTES = 8192;

type FirebaseResult =
  | { status: number; providerError?: unknown }
  | { failure: "not-started" | "unknown" };

export interface FirebaseRequest {
  ready: Promise<boolean>;
  send(body: string, expiresAt: Date): Promise<FirebaseResult>;
  started(): boolean;
  close(): void;
}

// read only bounded structured rejection evidence
const parseProviderError = (chunks: Buffer[]): unknown => {
  try {
    return JSON.parse(Buffer.concat(chunks).toString("utf8")) as unknown;
  } catch {
    return undefined;
  }
};

// prepare one request without sending headers or body before verified tls
export const openFirebaseRequest = (
  endpoint: URL,
  authorization: string,
  expiresAt: Date
): FirebaseRequest => {
  let markReady!: (ready: boolean) => void;
  // keep connection readiness separate from a provider response
  const connected = new Promise<boolean>((resolve) => {
    markReady = resolve;
  });
  let finish!: (result: FirebaseResult) => void;
  // retain the result through local refusal, response or failure
  const outcome = new Promise<FirebaseResult>((resolve) => {
    finish = resolve;
  });
  const deadline = performance.now() + TIMEOUT_MS;
  // keep the elapsed transport cap even if the wall clock changes
  const remainingTime = (effectiveExpiry: Date): number =>
    Math.min(
      deadline - performance.now(),
      Math.min(expiresAt.getTime(), effectiveExpiry.getTime()) - Date.now()
    );
  let timer: NodeJS.Timeout;
  let settled = false;
  let started = false;
  const outgoing = request(endpoint, {
    headers: {
      Authorization: `Bearer ${authorization}`,
      "Content-Type": "application/json",
    },
    method: "POST",
    rejectUnauthorized: true,
  });

  // settle and release the bounded turn exactly once
  const settle = (result: FirebaseResult): void => {
    // socket, response and timeout events may race to finish
    if (settled) {
      return;
    }
    settled = true;
    clearTimeout(timer);
    markReady(false);
    finish(result);
  };

  // distinguish a connection failure from a possibly accepted request
  const close = (): void => {
    settle({ failure: started ? "unknown" : "not-started" });
    outgoing.destroy();
  };

  outgoing.on("error", close);
  outgoing.once("close", () => {
    // a premature close has no definitive provider response
    if (!settled) {
      close();
    }
  });
  outgoing.once("socket", (socket) => {
    // require a verified tls socket for both new and reused connections
    if (!(socket instanceof TLSSocket)) {
      close();
      return;
    }
    // settle readiness only after successful hostname and chain checks
    const onSecure = (): void => {
      // a failed or closed negotiation cannot enter admission
      if (socket.authorized && !socket.destroyed) {
        markReady(true);
      } else {
        close();
      }
    };
    // a reused or already secured socket has already completed verification
    if (socket.authorized) {
      onSecure();
    } else {
      socket.once("secureConnect", onSecure);
    }
  });
  outgoing.once("response", (response) => {
    const { statusCode: status } = response;
    const parseError = status === 403 || status === 404;
    const chunks: Buffer[] = [];
    let bytes = 0;
    response.on("error", close);
    response.on("data", (chunk: Buffer) => {
      bytes += chunk.length;
      // stop a peer from holding custody with an unbounded response
      if (bytes > MAX_RESPONSE_BYTES) {
        close();
        return;
      }
      // retain bytes only for exact destination rejection
      if (parseError) {
        chunks.push(chunk);
      }
    });
    response.once("end", () => {
      // classify only a complete response with a known status
      if (!response.complete || status === undefined) {
        close();
      } else {
        settle({
          status,
          providerError: parseError ? parseProviderError(chunks) : undefined,
        });
      }
    });
  });
  timer = setTimeout(close, Math.max(0, remainingTime(expiresAt)));

  return {
    ready: connected,
    // end exactly once, with no async gap between the final gate and the write
    send(body, effectiveExpiry) {
      const remaining = remainingTime(effectiveExpiry);
      // do not start a new request on expired or lost connection custody
      if (!started && !settled) {
        // leave a refusal definitely unsubmitted
        if (
          remaining <= 0 ||
          outgoing.destroyed ||
          !outgoing.socket?.writable ||
          outgoing.socket.destroyed
        ) {
          close();
          return outcome;
        }
        clearTimeout(timer);
        timer = setTimeout(close, remaining);
        started = true;
        // any interruption after handing bytes to node is uncertain
        try {
          outgoing.end(body);
        } catch {
          close();
        }
      }
      return outcome;
    },
    started: () => started,
    // an unused connection must close without ever flushing a request
    close: () => {
      if (!settled) {
        close();
      }
    },
  };
};
