import type { FirebaseRequest } from "../../server/lib/firebaseTransport";

// adapt a response fixture at the connected provider write boundary
export const openFixtureFirebaseRequest = (
  submit: typeof fetch,
  endpoint: URL,
  authorization: string
): FirebaseRequest => {
  let started = false;
  return {
    ready: Promise.resolve(true),
    // record the payload only when the sender hands it to transport
    async send(body) {
      started = true;
      // classify a broken fixture transport as an uncertain write
      try {
        const response = await submit(endpoint.href, {
          body,
          headers: { Authorization: `Bearer ${authorization}` },
          method: "POST"
        });
        const parseError = response.status === 403 || response.status === 404;
        return {
          status: response.status,
          providerError: parseError
            ? await response.json().catch(() => undefined)
            : undefined
        };
      } catch {
        return { failure: "unknown" };
      }
    },
    started: () => started,
    // no socket or timer is owned by this fixture
    close: () => undefined
  };
};
