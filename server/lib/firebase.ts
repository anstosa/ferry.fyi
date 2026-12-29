import { createPrivateKey, type KeyObject } from "node:crypto";

import { isKeyOf, isObject } from "shared/lib/objects";

interface FirebaseServiceAccount {
  project_id: string;
  client_email?: string;
  private_key?: string;
}

interface FirebaseOAuthIdentity {
  email: string;
  key: KeyObject;
}

let cached:
  | {
      encoded: string;
      project: string | undefined;
      identity: FirebaseOAuthIdentity;
    }
  | undefined;

// parse the configured service account without exposing credential contents
export const parseFirebaseServiceAccount = (
  encodedServiceAccount: string,
  configuredProjectId = process.env.FIREBASE_PROJECT_ID
): FirebaseServiceAccount => {
  let account: unknown;
  // omit json parser excerpts from startup errors
  try {
    account = JSON.parse(
      Buffer.from(encodedServiceAccount, "base64").toString()
    );
  } catch {
    throw new Error("FIREBASE_SERVICE_ACCOUNT is not valid JSON");
  }
  // require the server project identity on every parsed credential
  if (
    !isObject(account) ||
    !isKeyOf(account, "project_id") ||
    typeof account.project_id !== "string"
  ) {
    throw new Error("FIREBASE_SERVICE_ACCOUNT has no project_id");
  }
  // keep environment and provider project routing aligned
  if (configuredProjectId && account.project_id !== configuredProjectId) {
    throw new Error(
      "FIREBASE_SERVICE_ACCOUNT project does not match FIREBASE_PROJECT_ID"
    );
  }
  return account as FirebaseServiceAccount;
};

// reuse validated identity without a dormant firebase sdk send path
export const getFirebaseOAuthIdentity = ():
  FirebaseOAuthIdentity | undefined => {
  const encoded = process.env.FIREBASE_SERVICE_ACCOUNT;
  const project = process.env.FIREBASE_PROJECT_ID;
  // development can leave push unconfigured
  if (!encoded) {
    return undefined;
  }
  // reject credential replacement until the new identity is validated
  if (cached?.encoded === encoded && cached.project === project) {
    return cached.identity;
  }
  const account = parseFirebaseServiceAccount(encoded, project);
  // accept only the configured service account's signing fields
  if (
    typeof account.client_email !== "string" ||
    !account.client_email ||
    typeof account.private_key !== "string"
  ) {
    throw new Error("FIREBASE_SERVICE_ACCOUNT has no OAuth signing identity");
  }
  let key: KeyObject;
  // avoid including malformed private key content in startup errors
  try {
    key = createPrivateKey(account.private_key);
  } catch {
    throw new Error("FIREBASE_SERVICE_ACCOUNT has an invalid signing key");
  }
  // use the standard service account key type required by Google
  if (key.asymmetricKeyType !== "rsa") {
    throw new Error("FIREBASE_SERVICE_ACCOUNT requires an RSA signing key");
  }
  const identity = { email: account.client_email, key };
  cached = { encoded, project, identity };
  return identity;
};

// require configured credentials in production before the service starts
if (
  !process.env.FIREBASE_SERVICE_ACCOUNT &&
  process.env.NODE_ENV === "production"
) {
  throw new Error("FIREBASE_SERVICE_ACCOUNT is not set");
}
// require an explicit provider project in production
if (!process.env.FIREBASE_PROJECT_ID && process.env.NODE_ENV === "production") {
  throw new Error("FIREBASE_PROJECT_ID is not set");
}
getFirebaseOAuthIdentity();
