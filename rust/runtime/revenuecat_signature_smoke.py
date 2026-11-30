"""Compare the RevenueCat signature boundary with the installed Node verifier."""

import base64
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ORACLE = r"""
import { readFileSync } from "node:fs";
import { parseRevenueCatWebhook, verifyRevenueCatWebhook } from "~/lib/revenueCat";

const body = Buffer.from('{"event":{"id":"fixture"}}\r\n');
const authorization = "Bearer disposable-revenuecat-fixture";
const digest = "f7d81bf254e81403b8832d16026c2bd9f35cd06be9afeb773402b34a3457eea6";
const signature = "v1=ignored,t=1.8e9,v1=" + digest.toUpperCase() + "=ignored";
const verify = (delta: number, bytes = body, auth = authorization) =>
  verifyRevenueCatWebhook({
    authorization: auth,
    body: bytes,
    environment: "sandbox",
    now: new Date(1800000000999 + delta),
    signature,
  });
process.stdout.write(JSON.stringify([
  verify(0),
  verify(-300000),
  verify(300000),
  verify(-301000),
  verify(301000),
  verify(0, body.subarray(0, body.length - 2)),
  verify(0, body, "bearer disposable-revenuecat-fixture"),
]) + "\n");
const inputs: string[] = JSON.parse(readFileSync(0, "utf8"));
for (const input of inputs) {
  try {
    const result = parseRevenueCatWebhook(Buffer.from(input, "base64"), "sandbox");
    if (result === null) process.stdout.write("null\n");
    else {
      const { eventTimestamp, ...properties } = result;
      process.stdout.write(JSON.stringify({
        ...properties, eventTimestampMs: eventTimestamp.getTime(),
      }) + "\n");
    }
  } catch {
    process.stdout.write('"coercion error"\n');
  }
}
"""

ENVELOPES = (
    (
        b'{"event":{"id":"first","id":"later","type":"TRANSFER","event_timestamp_ms":[["0x10"]],"environment":["SANDBOX"],'
        b'"app_id":"app","app_user_id":"11111111-1111-4111-B111-111111111111",'
        b'"original_app_user_id":"11111111-1111-4111-b111-111111111111",'
        b'"transferred_to":["11111111-1111-4111-8111-111111111111"]},"private":"ignored"}'
    ),
    b'{"event":{"id":"bad\xff","type":"TEST","event_timestamp_ms":null}}',
    b'{"event":{"id":"clock","type":"TEST","event_timestamp_ms":" -1.99 "}}',
    b'{"event":{"id":"fallback","type":"TEST","event_timestamp_ms":true,"environment":{}}}',
    b'{"event":{"id":"route","type":"TEST","event_timestamp_ms":0,"environment":"production"}}',
    b'{"event":{"id":"missing","type":"TEST"}}',
    b'{"event":{"id":"timeclip","type":"TEST","event_timestamp_ms":8640000000000001}}',
    b'{"event":{"id":"timestamp-error","type":"TEST","event_timestamp_ms":{"toString":null}}}',
    b'{"event":{"id":"environment-error","type":"TEST","event_timestamp_ms":1,"environment":{"toString":null}}}',
    b'\xef\xbb\xbf{"event":{"id":"bom","type":"TEST","event_timestamp_ms":0}}',
    b'{"event":true}',
    b'{"event":[',
)


def check(binary: Path) -> None:
    """Exercise exact bytes, release timing boundaries, and source header semantics."""
    executable = shutil.which("node")
    if executable is None:
        raise RuntimeError("Node is required for RevenueCat signature parity")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-revenuecat-signature-"
    ) as temp:
        script = Path(temp) / "revenuecat-fixture.ts"
        script.write_text(ORACLE)
        oracle = subprocess.run(
            [executable, ROOT / "scripts/register-esbuild.js", script],
            cwd=ROOT / "server",
            env={
                "LC_ALL": "C",
                "NODE_ENV": "test",
                "BASE_URL": "https://ferry.fyi",
                "REVENUECAT_SANDBOX_WEBHOOK_AUTHORIZATION": "Bearer disposable-revenuecat-fixture",
                "REVENUECAT_SANDBOX_WEBHOOK_HMAC_SECRET": "local-revenuecat-hmac-fixture-only",
            },
            capture_output=True,
            text=True,
            input=json.dumps([base64.b64encode(body).decode() for body in ENVELOPES]),
            timeout=10,
            check=True,
        )
        signature, *envelopes = oracle.stdout.splitlines()
        assert signature == "[true,true,true,false,false,false,false]"
        assert len(envelopes) == len(ENVELOPES)
    # compare the physical decoder with the installed source parser
    for body, envelope in zip(ENVELOPES, envelopes, strict=True):
        expected = json.loads(envelope)
        candidate = subprocess.run(
            [binary, "--verify-disposable-revenuecat-envelope"],
            env={"LC_ALL": "C"},
            input=body,
            capture_output=True,
            timeout=6,
            check=False,
        )
        # a thrown coercion is not the ordinary null result
        if expected == "coercion error":
            assert candidate.returncode != 0 and not candidate.stdout
        else:
            candidate.check_returncode()
            assert json.loads(candidate.stdout) == expected
    subprocess.run(
        [binary, "--verify-disposable-revenuecat-signature"],
        env={"LC_ALL": "C"},
        capture_output=True,
        timeout=6,
        check=True,
    )
    print(
        "RevenueCat fixture parity: raw signatures, replay bounds and minimal envelopes passed"
    )
