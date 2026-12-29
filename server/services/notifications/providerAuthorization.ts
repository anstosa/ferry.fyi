import { sign } from "node:crypto";

import { getFirebaseOAuthIdentity } from "~/lib/firebase";

const TOKEN_URL = "https://oauth2.googleapis.com/token";
const TOKEN_SCOPE = "https://www.googleapis.com/auth/firebase.messaging";
type OAuthIdentity = NonNullable<ReturnType<typeof getFirebaseOAuthIdentity>>;
let cached:
  | { identity: OAuthIdentity; accessToken: string; expiresAtMs: number }
  | undefined;

// use a scoped standard service account assertion and bounded oauth call
const requestProviderAuthorization = async (
  identity: OAuthIdentity
): Promise<string | undefined> => {
  try {
    const now = Math.floor(Date.now() / 1000);
    const header = Buffer.from(
      JSON.stringify({ alg: "RS256", typ: "JWT" })
    ).toString("base64url");
    const claims = Buffer.from(
      JSON.stringify({
        iss: identity.email,
        aud: TOKEN_URL,
        scope: TOKEN_SCOPE,
        iat: now,
        exp: now + 600,
      })
    ).toString("base64url");
    const signed = `${header}.${claims}`;
    const signature = sign(
      "RSA-SHA256",
      Buffer.from(signed),
      identity.key
    ).toString("base64url");
    const body = new URLSearchParams({
      grant_type: "urn:ietf:params:oauth:grant-type:jwt-bearer",
      assertion: `${signed}.${signature}`,
    });
    const response = await fetch(TOKEN_URL, {
      method: "POST",
      body,
      redirect: "error",
      signal: AbortSignal.timeout(5000),
    });
    // an oauth rejection never admits provider work
    if (!response.ok) {
      await response.body?.cancel().catch(() => undefined);
      return undefined;
    }
    const result = (await response.json()) as {
      access_token?: unknown;
      expires_in?: unknown;
    };
    // only accept a bounded provider token and valid lifetime
    if (
      typeof result.access_token !== "string" ||
      !/^[!-~]{1,8192}$/u.test(result.access_token) ||
      typeof result.expires_in !== "number" ||
      !Number.isFinite(result.expires_in) ||
      result.expires_in <= 0
    ) {
      return undefined;
    }
    cached = {
      identity,
      accessToken: result.access_token,
      expiresAtMs: now * 1000 + Math.min(result.expires_in, 3600) * 1000,
    };
    return cached.accessToken;
  } catch {
    return undefined;
  }
};

// obtain fresh oauth before subject/device custody
export const getNotificationAuthorization = (
  refresh = false
): Promise<string | undefined> => {
  // never attempt oauth without the configured identity
  try {
    const identity = getFirebaseOAuthIdentity();
    // a missing credential cannot use cached provider state
    if (!identity) {
      return Promise.resolve(undefined);
    }
    // a definitive unauthorized response requires a fresh exchange
    if (refresh) {
      cached = undefined;
    }
    // keep token renewal well clear of bounded provider requests
    if (
      cached?.identity === identity &&
      cached.expiresAtMs > Date.now() + 60_000
    ) {
      return Promise.resolve(cached.accessToken);
    }
    return requestProviderAuthorization(identity);
  } catch {
    return Promise.resolve(undefined);
  }
};
