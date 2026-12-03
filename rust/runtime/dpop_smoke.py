"""Compare bounded ES256 DPoP verification with the installed Node middleware."""

import json
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIXTURE_ENVIRONMENT = "FERRY_LOCAL_DPOP_FIXTURE_JSON"
ORACLE = r"""
const crypto = require("node:crypto");
const express = require("express");
const { auth } = require("express-oauth2-jwt-bearer");
const jose = require("express-oauth2-jwt-bearer/node_modules/jose");

const ISSUER = "https://dpop-fixture.invalid/";
const AUDIENCE = "dpop-fixture";
const PATH = "/resource/~camera";

// calculate the source package's exact ath spelling
function accessTokenHash(token) {
  return jose.base64url.encode(crypto.createHash("sha256").update(token).digest());
}

// mutate signed bytes without changing compact shape
function corruptSignature(proof) {
  const fields = proof.split(".");
  const first = fields[2][0] === "A" ? "B" : "A";
  fields[2] = first + fields[2].slice(1);
  return fields.join(".");
}

// execute every case against the installed middleware on loopback
async function main() {
  const accessKeys = await jose.generateKeyPair("ES256");
  const accessPublic = await jose.exportJWK(accessKeys.publicKey);
  const proofKeys = await jose.generateKeyPair("ES256");
  const proofPublic = await jose.exportJWK(proofKeys.publicKey);
  const thumbprint = await jose.calculateJwkThumbprint(proofPublic);
  const sourceNow = Math.floor(Date.now() / 1000);

  // issue one synthetic DPoP-bound access token
  async function accessToken(boundThumbprint) {
    return new jose.SignJWT({ cnf: { jkt: boundThumbprint } })
      .setProtectedHeader({ alg: "ES256", typ: "JWT" })
      .setIssuer(ISSUER)
      .setAudience(AUDIENCE)
      .setSubject("disposable-dpop-fixture")
      .setIssuedAt(sourceNow)
      .setExpirationTime(sourceNow + 300)
      .sign(accessKeys.privateKey);
  }

  const token = await accessToken(thumbprint);
  const wrongThumbprintToken = await accessToken("wrong-confirmation-thumbprint");
  const app = express();
  app.get(
    PATH,
    auth({
      issuer: ISSUER,
      audience: AUDIENCE,
      publicKey: accessPublic,
      tokenSigningAlg: "ES256",
      dpop: { enabled: true, required: true },
    }),
    (_request, response) => response.status(204).end(),
  );
  app.use((error, _request, response, _next) => {
    response.status(error.status || 500).json({ code: error.code || "unknown" });
  });

  const server = await new Promise((resolve, reject) => {
    const candidate = app.listen(0, "127.0.0.1", () => resolve(candidate));
    candidate.once("error", reject);
  });
  try {
    const port = server.address().port;
    const canonicalUrl = `http://127.0.0.1:${port}${PATH}`;
    const proofUrl = `http://127.0.0.1:${port}/resource/%7ecamera?ignored=yes#fragment`;

    // sign one protected embedded-jwk proof
    async function signProof(access, overrides = {}) {
      return new jose.SignJWT({
        htu: proofUrl,
        htm: "get",
        iat: sourceNow,
        jti: crypto.randomUUID(),
        ath: accessTokenHash(access),
        ...overrides,
      })
        .setProtectedHeader({ alg: "ES256", typ: "application/dpop+jwt", jwk: proofPublic })
        .sign(proofKeys.privateKey);
    }

    const validProof = await signProof(token);
    const cases = [
      { name: "signed success", access_token: token, proof: validProof, expected: "ok" },
      { name: "lower clock boundary", access_token: token, proof: await signProof(token, { iat: sourceNow - 300 }), expected: "ok" },
      { name: "upper clock boundary", access_token: token, proof: await signProof(token, { iat: sourceNow + 30 }), expected: "ok" },
      { name: "method mismatch", access_token: token, proof: await signProof(token, { htm: "POST" }), expected: "method" },
      { name: "URL mismatch", access_token: token, proof: await signProof(token, { htu: `http://127.0.0.1:${port}/other` }), expected: "url" },
      { name: "access-token hash mismatch", access_token: token, proof: await signProof(token, { ath: accessTokenHash(token + "x") }), expected: "ath" },
      { name: "confirmation mismatch", access_token: wrongThumbprintToken, proof: await signProof(wrongThumbprintToken), expected: "thumbprint", thumbprint: "wrong-confirmation-thumbprint" },
      { name: "too old", access_token: token, proof: await signProof(token, { iat: sourceNow - 301 }), expected: "iat" },
      { name: "too far ahead", access_token: token, proof: await signProof(token, { iat: sourceNow + 31 }), expected: "iat" },
      { name: "bad signature", access_token: token, proof: corruptSignature(validProof), expected: "signature_invalid" },
    ];

    // freeze only the middleware's DPoP source clock at the generated second
    Date.now = () => sourceNow * 1000;
    // compare each expected source verdict before exporting it to Rust
    for (const fixture of cases) {
      const response = await fetch(canonicalUrl, {
        method: "GET",
        headers: {
          authorization: `DPoP ${fixture.access_token}`,
          dpop: fixture.proof,
        },
      });
      await response.arrayBuffer();
      const shouldPass = fixture.expected === "ok";
      // reject any oracle result that does not match the intended case
      if ((response.status === 204) !== shouldPass) {
        throw new Error(`${fixture.name} produced unexpected middleware status ${response.status}`);
      }
      fixture.thumbprint ??= thumbprint;
      fixture.method = "GET";
      fixture.url = canonicalUrl;
      fixture.now_milliseconds = sourceNow * 1000;
    }
    process.stdout.write(JSON.stringify({ cases }) + "\n");
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

main().catch((error) => {
  process.stderr.write(String(error.stack || error) + "\n");
  process.exitCode = 1;
});
"""


def check(binary: Path) -> None:
    """Run actual middleware cases and hand the signed document to Rust."""
    executable = shutil.which("node")
    # require the installed source oracle
    if executable is None:
        raise RuntimeError("Node is required for DPoP source parity")
    oracle = subprocess.run(
        [executable, "-e", ORACLE],
        cwd=ROOT,
        env={"LC_ALL": "C", "NODE_ENV": "test"},
        capture_output=True,
        text=True,
        timeout=15,
        check=True,
    )
    document = json.loads(oracle.stdout)
    assert len(document["cases"]) == 10
    candidate = subprocess.run(
        [binary, "--verify-disposable-dpop-proof"],
        env={
            "LC_ALL": "C",
            FIXTURE_ENVIRONMENT: json.dumps(document, separators=(",", ":")),
        },
        capture_output=True,
        text=True,
        timeout=8,
        check=False,
    )
    candidate.check_returncode()
    assert not candidate.stdout and not candidate.stderr
