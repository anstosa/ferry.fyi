// exercise the current TypeScript verifier, with test credentials only
const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createHmac } = require("node:crypto");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const {
  verifyRevenueCatWebhook,
} = require("../../../server/lib/revenueCat.ts");

const authorization = "fixture authorization";
const key = "local signature fixture";
const exact = Buffer.from(' {"event":{"id":"event-A"}} ');
const changed = Buffer.concat([exact, Buffer.from("\n")]);
process.env.REVENUECAT_SANDBOX_WEBHOOK_AUTHORIZATION = ` ${authorization} `;
process.env.REVENUECAT_SANDBOX_WEBHOOK_HMAC_SECRET = ` ${key} `;
const auth = {
  valid: authorization,
  none: undefined,
  wrong: "Fixture authorization",
};

// use the same fixture rows as the Rust verification-policy tests
const lines = readFileSync(
  "rust/src/http/revenue_cat_signature_cases.tsv",
  "utf8"
)
  .trimEnd()
  .split("\n");
// use Node HMAC with a locally generated tag; do not persist tags or secrets
for (const line of lines) {
  const [name, now, signedAt, header, provided, bodyMode, expected] =
    line.split("\t");
  assert.ok(Object.hasOwn(auth, provided));
  const tag = createHmac("sha256", key)
    .update(`${signedAt}.`)
    .update(exact)
    .digest("hex");
  const signature = header
    .replaceAll("TAG", tag)
    .replaceAll("UP", tag.toUpperCase());
  assert.equal(
    verifyRevenueCatWebhook({
      authorization: auth[provided],
      body: bodyMode === "exact" ? exact : changed,
      environment: "sandbox",
      now: new Date(Number(now)),
      signature,
    }),
    expected === "yes",
    name
  );
}
process.stdout.write(
  `RevenueCat signature oracle matched ${lines.length} cases\n`
);
