import { generateKeyPairSync, verify } from "node:crypto";

import { afterEach, describe, expect, it, vi } from "vitest";

import { getNotificationAuthorization } from "../../server/services/notifications/providerAuthorization";

describe("fixed notification OAuth preparation", () => {
  // restore process state after each synthetic auth fixture
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
  });

  // verify this repository's provider JWT using a fresh synthetic key pair
  it("signs a bounded Firebase scope assertion and explicitly refreshes a cached token", async () => {
    const { privateKey, publicKey } = generateKeyPairSync("rsa", {
      modulusLength: 2048
    });
    const encodedKey = privateKey.export({ format: "pem", type: "pkcs8" });
    vi.stubEnv("FIREBASE_PROJECT_ID", "notification-fixture");
    vi.stubEnv(
      "FIREBASE_SERVICE_ACCOUNT",
      Buffer.from(
        JSON.stringify({
          project_id: "notification-fixture",
          client_email: "synthetic-account@notification-fixture.invalid",
          private_key: encodedKey
        })
      ).toString("base64")
    );
    const transport = vi
      .fn<typeof globalThis.fetch>()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            access_token: "synthetic-token-1",
            expires_in: 3600
          })
        )
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            access_token: "synthetic-token-2",
            expires_in: 3600
          })
        )
      );
    vi.stubGlobal("fetch", transport);

    await expect(getNotificationAuthorization(true)).resolves.toBe(
      "synthetic-token-1"
    );
    await expect(getNotificationAuthorization()).resolves.toBe(
      "synthetic-token-1"
    );
    expect(transport).toHaveBeenCalledOnce();
    const [url, request] = transport.mock.calls[0];
    expect(url).toBe("https://oauth2.googleapis.com/token");
    expect(request?.redirect).toBe("error");
    expect(request?.signal).toBeInstanceOf(AbortSignal);
    const form = request?.body as URLSearchParams;
    expect(form.get("grant_type")).toBe(
      "urn:ietf:params:oauth:grant-type:jwt-bearer"
    );
    const [header, payload, signature] = form.get("assertion")!.split(".");
    const claims = JSON.parse(Buffer.from(payload, "base64url").toString());
    expect(JSON.parse(Buffer.from(header, "base64url").toString())).toEqual({
      alg: "RS256",
      typ: "JWT"
    });
    expect(claims).toMatchObject({
      aud: url,
      iss: "synthetic-account@notification-fixture.invalid",
      scope: "https://www.googleapis.com/auth/firebase.messaging"
    });
    expect(claims.exp - claims.iat).toBe(600);
    expect(
      verify(
        "RSA-SHA256",
        Buffer.from(`${header}.${payload}`),
        publicKey,
        Buffer.from(signature, "base64url")
      )
    ).toBe(true);
    await expect(getNotificationAuthorization(true)).resolves.toBe(
      "synthetic-token-2"
    );
    expect(transport).toHaveBeenCalledTimes(2);
  });
});
