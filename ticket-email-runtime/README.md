# Wave2Go email classifier and PDF ticket-code decoder

Two separate trust boundaries:

- The native web image runs `classify` on raw MIME only from the dedicated,
  authenticated Cloudflare Email Worker. The first ordered
  `Authentication-Results` field must have Cloudflare's receiving MX
  identity and one aligned DMARC pass. Use only on that [documented event
  path](https://developers.cloudflare.com/email-service/api/route-emails/email-handler/#verify-authentication-results-headers).
  Domain-level authentication is not independent proof of a specific mailbox.
  The RFC5322 author, not SMTP MAIL FROM or an embedded author's address, owns
  a customer-forwarded receipt. Only validated direct Wave2Go mail uses the
  receipt's separate customer address. The classifier does not open PDFs.
- The independent role-less PDF task receives only the selected PDF bytes
  from the native web task. It cannot receive email or decide account or send
  destinations. A non-root child renders the original PDF and reads its
  barcodes without app credentials or network access. Separate manual and mail
  instances retain independent capacity. Only inherited in-memory scratch
  descriptors carry document bytes and decoded codes; no source, page or code
  bytes are written to disk.

## Eligible inputs and decoding

The v1 service supports static PDFs that open without a password and reads
CODE128 and QR barcodes from their rendered pages. It does not unlock
documents, modify permissions, extract text or run OCR. The strict structural preflight admits only the standard security
handler and only when the empty user password verifies; it never tries a
supplied password. The fixed decode path does not import or execute
`extract.py` or `pdf_processor.py`; they remain for legacy local tests, not
part of the renderer image. The legacy `/parse` route rejects new requests.

Owner-password-only protection qualifies when its user permissions grant
printing (bit 3). A bounded raster preview of at most 150 DPI is treated as a
low quality print, so high quality printing (bit 12) and content copying are
not required. Documents needing a user password, nonstandard security
handlers and protection that denies printing still fail closed. PDFium must
agree with the preflight on whether the document is protected. pypdf has no
AES provider in the image, so AES-protected input is currently rejected in the
preflight. Do not test with private receipts. Use synthetic fixtures. Interactive
forms and unsupported widget/popup content are rejected rather than silently
omitted.

The CPU-only, single-threaded child uses [pypdfium2 5.16.0 and its bundled
PDFium 8218](https://pypi.org/project/pypdfium2/5.16.0/) for rendering and
[zxing-cpp 3.2.1](https://pypi.org/project/zxing-cpp/3.2.1/) only to read
CODE128 and QR codes directly from the rendered BGR bitmap. Hash-pinned
standard Linux wheels neither enable V8 nor initialize forms. Only valid
symbols with trimmed, printable text of at most 2,048 UTF-8 bytes are kept,
deduplicated in page order. Wheel-installed library notices remain in
the image under the corresponding package metadata and license directories.
A page requires completion from the [pinned PDFium progressive
API](https://pdfium.googlesource.com/pdfium/+/5eeb6e4bd09f3bc1823edf9e27b3ef61bfb31025/public/fpdf_progressive.h),
and the bitmap remains live through decoding. The bounds are a 2,200-pixel
longest edge, 4,000,000 pixels and a 12 MiB bitmap per page, rendering up to
150 DPI, 12 pages and 50 codes per document. CPU time is capped at eight
seconds, address space at 512 MiB, and file output at the 102,567-byte maximum
reply.
The parent gives one request a shared 15-second maximum, including at most
three seconds for request headers/body, nine seconds for the child and three
seconds for the reply.

## Local verification

```sh
uv venv --python 3.13 /tmp/ferry-ticket-parser
uv pip install --python /tmp/ferry-ticket-parser/bin/python --require-hashes \
  --only-binary :all: -r ticket-email-runtime/mime-requirements.txt \
  -r ticket-email-runtime/pdf-requirements.txt -r ticket-email-runtime/render-requirements.txt
/tmp/ferry-ticket-parser/bin/python -B -m unittest discover -s ticket-email-runtime
node --test infra/cloudflare/ticket-email-worker.test.mjs
terraform -chdir=infra/aws/terraform validate
terraform -chdir=infra/aws/terraform test -filter=tests/ticket_email.tftest.hcl
docker build -t ferry-ticket-pdf:local ticket-email-runtime
```

The subprocess tests compile the confinement launcher using the host compiler
and assert socket creation and write opens are denied, resource limits apply,
and two synthetic pages survive the actual confined helper call. The Docker build is
local only. It does not publish or activate a task.

## Adapter contracts

- `classify` accepts raw MIME on stdin (20 MiB maximum, 256 KiB top-level
  headers) and returns one bounded JSON object. Use `--metadata-only` before
  acknowledgment, and run it without arguments when selecting attachment
  bytes for import. Status 2 is a permanent unsupported message; other
  nonzero statuses are temporary. Version 1 combines one validated author and
  owner mailbox with a transport-independent receipt digest, stable order and
  provider-auth statement. The Rust owner validates these before persistence.
- `POST /decode-v1` accepts one fixed-length raw PDF with
  `Content-Type: application/pdf`. Require exactly one
  `X-Ferry-Ticket-Pdf-Max-Pages` (up to 12),
  `X-Ferry-Ticket-Pdf-Max-Codes` (up to 50), and
  `X-Ferry-Ticket-Pdf-Timeout-Ms` (up to 15,000). The retired `/parse` and
  `/render-v1` image paths return 410 without reading the body.
- An HTTP 200 uses `application/vnd.ferry.ticket-codes.v1`: magic
  `FFYTKT1\n`, a four-byte page count, a four-byte code count and a one-byte
  truncation flag, then for each code a one-byte kind (1 CODE128, 2 QR), a
  two-byte UTF-8 length and the text. Integers are unsigned and big-endian.
  Codes beyond the requested budget are dropped in page order and set the
  flag. Output is published only after every page decodes; the native owner
  independently validates the full frame. A PDF without codes is a
  successful empty reply. HTTP 422 is definitive unsupported input or a
  document limit; 503 is temporary, including child failures and deadlines.
  Errors do not return PDF content or routing data. `GET /healthz` is only a
  local process probe, not permission/architecture or storage qualification.
- Retest strict preflight policy on pypdf upgrades and requalify the
  confined decoder and its symbol output on either native wheel update.

## Activation gates

The Terraform configuration is off by default. Use a qualified ARM64 image
digest in private ECR and reviewed existing startup-only private ECR API,
ECR Docker and Logs interface endpoints. The task uses the private-app
subnets and existing S3 gateway for image layers; no new default Internet
route is added. Endpoint access is not process isolation: validate both
successful Fargate startup and denied parser subprocess networking. The SG
does not block AmazonProvidedDNS. Prove on actual Fargate that no task-role
credentials are available, the process limits apply, and temporary
descriptors are destroyed. A successful local Docker build is not that proof.

The nonsecret `ticket_email_runtime_wiring` output names only the classifier
and private PDF service. Set them only in a qualified native task revision.
Neither the parser infrastructure nor this output enables mail reception,
processing, or sending. Forward Email credentials are injected only into
that native web task, not the parser or Cloudflare. Configure the distinct
ingress and replay secrets through their managed stores, never a Terraform
value or log. Keep the Cloudflare route and native activation flags inactive
until the [mail runbook](../docs/email-ticket-import.md) qualification gates
pass. Do not change the domain's existing MX.
